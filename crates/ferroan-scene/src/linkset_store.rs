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
// EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
// ARE DISCLAIMED. IN NO EVENT SHALL THE CONTRIBUTORS BE LIABLE FOR ANY
// DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES
// (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES;
// LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND
// ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
// (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
// SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
//
// Source/OpenSim.Region.Framework/Scenes/LinksetData.cs at
// 7dbaf74dd6d4c520d31875b7e37a31fade29323a has no licence header.
// LICENSE.txt at that revision says OpenSimulator-originated code is BSD
// (Copyright (c) Contributors, http://opensimulator.org/, the notice above)
// and new Tranquillity files are MPL-2.0:
//
// Copyright (c) 2025 Utopia Skye LLC
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// The file's history in Tranquillity starts in 2023, so which of the two
// applies is not certain. This port keeps both. Both allow the port to
// form part of Ferroan's MIT-licensed work.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.Framework/Scenes/LinksetData.cs
//     (`LINKSETDATA_MAX` 15, the constructor 30–35, `AddOrUpdateLinksetDataKey`
//      127–157, `Clear` 42–50, `DeleteLinksetDataKey` 170–194,
//      `FindLinksetDataKeys` 205–221, `GetLinksetDataSubList` 229–243,
//      `LinksetDataCountMatches` 250–267, `LinksetDataMultiDelete` 270–305,
//      `LinksetDataOverLimit` 307–312, `ReadLinksetData` 364–377,
//      `LinksetDataAccountingDelta` 385–391, `CheckPassword` 417–421,
//      `CheckPasswordAndGetValue` 424–427 and `GetCost` 440–457)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// That file is byte-identical at Pin9 41f18f983bb2bfc82e033fed410d361ba57d5aa4
// (git blob bedc85c3254ec682bd6e33be4df4ac9dd3a53da3 at both revisions), so the
// row's "compiled Pin9 call" and this Pin10 port read the same bytes.
// The six methods Q600 left to P5.49 (Q601) are ported here; `Count` 52–58 is
// not, because no method inside that file calls it. `MergeLinksetData` 321–355
// and the stored column belong to P5.50 (Q667);
// `SerializeLinksetData` 60–67 and `DeserializeLinksetData` 69–115 are the
// existing parser's, in `payloads.rs` and `xml.rs`, and the old-format
// fallback at 84–105 is not ported here.
//
// The LLS functions are
// `Source/OpenSim.Region.ScriptEngine.Shared/Api/LSL_Api.cs` 21306–21553,
// with the `linkset_data` event and the empty-value-is-a-delete rule, and so
// is part of `Count` 52–58, which no method inside this file calls: three of
// its four callers are `llLinksetDataCountKeys` (21354) and the Phlox
// shim's `Source/Phlox.ScriptEngine/LSLSystemAPI.cs` 17123 and 17248, and
// those rows are P4.G4.1, P4.G4.2 and P4.G4.3 (Q440, Q441, Q442). The
// fourth is the link-merge path at
// `Source/OpenSim.Region.Framework/Scenes/SceneObjectGroup.cs` 4335, in the
// same block that calls `MergeLinksetData` 321–355, and that one is P5.50
// (Q667) with the merge. No row owns `Count` alone.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The live linkset data store: the write, the read, the password, the byte
//! account (Q600) and the delete, the find, the list, the count and the reset
//! (Q601).
//!
//! Tranquillity keeps one [`LinksetStore`] on the root prim of a linkset
//! (`SceneObjectPart.LinksetData`). There is no packet and no capability for
//! it: the only limit is [`LINKSETDATA_MAX`], and the cost of an entry is the
//! UTF-8 length of its key, plus its value when the value is not whitespace,
//! plus `max(password length, 32)` when a password is set.
//!
//! Two behaviours of the pin are kept exactly and are easy to get wrong. The
//! full-store test runs *before* the blank-key test and before the old cost of
//! an update is removed, so a store at the cap refuses even a write that would
//! shrink an entry, and one write can carry `BytesUsed` past
//! [`LINKSETDATA_MAX`] and still answer success (TB224, section 5 item 6 of
//! [the plan](../../../docs/plans/PHASE5-REGION-FEATURES.md), decided by the
//! maintainer on 10 December 2026). And an entry whose stored password is
//! empty accepts *any* supplied pass, including one that is not empty, while
//! the comment above that line in the pin describes the opposite.
//!
//! The three pattern methods — [`LinksetStore::find_keys`],
//! [`LinksetStore::count_matches`] and [`LinksetStore::multi_delete`] — run the
//! pattern through `ferroan-regex`, the port of .NET's engine D131 authorises:
//! P4.34 (Q322) for a pattern the runtime refuses, which raises
//! `RegexParseException.Message` exactly as the pin's `Regex` constructor does,
//! and P4.34d (Q325) for the match. The pin builds its `Regex` with no match
//! timeout, so section 5 item 15 of the plan — decided by the maintainer on
//! 10 December 2026 — has Ferroan add one under
//! [`ferroan_diag::LINKSET_PATTERN_MATCH_TIMEOUT`], one deadline per call rather
//! than per key, and the recording keeps the pin's unbounded match.
//!
//! Nothing in this crate holds a store yet. The rows that wire it are the
//! LLS functions, which call [`LinksetStore::add_or_update_key`] and
//! [`LinksetStore::read_key`] and post `linkset_data` on a 0 (P4.G4.1, Q440),
//! the protected ones and the delete (P4.G4.2, Q441), the four pattern calls
//! that return an LSL list (P4.G4.3, Q442), and the stored column, which
//! persists [`LinksetStore::to_payload`] and loads a blob back (P5.50, Q667).
//! These rows are the store and its recording.
//!
//! The keys are held in a [`BTreeMap`], so they are ordered ordinally. The
//! pin's `SortedList<string, LinksetDataEntry>` orders them with
//! `Comparer<string>.Default`, which is `String.CompareTo` and therefore
//! culture-sensitive; the two orders differ, and for a key built from
//! U+001C–U+001F only so does the membership, because that culture makes the
//! four compare equal and so `SortedList` holds one entry for them
//! (`docs/found/Q600.md`). Otherwise the difference reaches only the key
//! sequence — inside the stored JSON document, whose members are the same either
//! way and whose read path re-sorts, and in the arrays
//! [`LinksetStore::sub_list`], [`LinksetStore::find_keys`] and
//! [`MultiDelete::keys`] answer, whose members are the same either way.

use std::collections::BTreeMap;

use ferroan_regex::{MatchBound, MatchClock, MatchError};

use crate::payloads::{self, utf8_len};

/// `LinksetData.LINKSETDATA_MAX` (15): the byte account a fresh store opens
/// with, and the figure [`LinksetStore::over_limit`] tests.
pub const LINKSETDATA_MAX: i32 = 131_072;

/// The cost a stored password adds when it is shorter than this
/// (`LinksetDataEntry.GetCost` 456, "For parity, the password adds 32 bytes
/// regardless of the length. See LL caveats").
const PASSWORD_FLOOR: i32 = 32;

/// The pin's `AddOrUpdateLinksetDataKey` return codes (120–126). The doc
/// comment above that method says −1 for protected data and −1 for a blank
/// key; the code returns 2 for a blank key and never reports protection here,
/// and the code is what a script observes.
pub mod code {
    /// 0: the entry was added or updated (156).
    pub const OK: i32 = 0;
    /// 1: `BytesFree` was already at or below 0 (131–132).
    pub const NO_MEMORY: i32 = 1;
    /// 2: the key was blank (134–135), or the stored value already equals the
    /// new one (142–143).
    pub const NO_UPDATE: i32 = 2;
    /// −1: the stored password did not match the supplied one (139–140).
    pub const PROTECTED: i32 = -1;
}

/// `DeleteLinksetDataKey`'s three answers (165–169). They are not the write
/// codes' meanings: 1 is a password that did not match and −1 is the absence of
/// a key, where a write's 1 is a full store and its −1 is the same mismatch.
pub mod delete {
    /// 0: the key was removed and its cost given back (189–193).
    pub const REMOVED: i32 = 0;
    /// 1: the stored password did not match the supplied one (186–187).
    pub const PROTECTED: i32 = 1;
    /// −1: a blank key (172–175), an empty store (179–180), or no such key
    /// (183–184).
    pub const NO_KEY: i32 = -1;
}

/// Section 5 item 15 of [the plan](../../../docs/plans/PHASE5-REGION-FEATURES.md),
/// decided by the maintainer on 10 December 2026: Ferroan bounds a linkset
/// pattern match the pin runs unbounded, and the bound carries its own
/// [LIMITS.md](../../../docs/LIMITS.md) id rather than `regex.match-timeout`,
/// which D131's 250 ms gives to the `os` regex calls (P4.34 through P4.34f).
///
/// The pin's three pattern methods build `new Regex(pattern,
/// RegexOptions.CultureInvariant)` at 208, 257 and 280 with no match timeout,
/// and no `REGEX_DEFAULT_MATCH_TIMEOUT` is set anywhere in `Source/`. The
/// deadline is one per call, not one per key: `FindLinksetDataKeys` asks about
/// every key, so a per-key deadline would bound the call at 250 ms times the
/// key count. A pattern that backtracks past it stops the call, which the pin
/// cannot do because it never stops.
const PATTERN_BOUND: MatchBound = MatchBound {
    id: ferroan_diag::LINKSET_PATTERN_MATCH_TIMEOUT,
    millis: 250,
    route: "linkset.pattern-match",
};

/// One stored entry: `LinksetDataEntry`'s `Value` and `Password` (413–415).
///
/// The pin's two string properties are nullable, and a null can only arrive
/// from a deserialized blob; a store built through
/// [`LinksetStore::add_or_update_key`] always holds both. Loading a stored
/// column into a live store is P5.50 (Q667).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinksetStoreEntry {
    value: String,
    password: String,
}

impl LinksetStoreEntry {
    /// `LinksetDataEntry.CheckPassword` (417–421). A comment above that line
    /// in the pin says an unprotected value is still protected when a pass is
    /// supplied; the code returns true whenever the stored password is empty,
    /// whatever the supplied pass is, and this port keeps the code.
    pub fn check_password(password: &str, pass: &str) -> bool {
        password.is_empty() || password == pass
    }

    /// `LinksetDataEntry.GetCost` (440–457): the UTF-8 length of `key`, plus
    /// the UTF-8 length of `value` when the value is not whitespace, plus
    /// `max(password length, 32)` when a password is set. A blank key costs 0.
    pub fn cost(key: &str, value: &str, password: &str) -> i32 {
        if is_blank(key) {
            return 0;
        }
        let mut cost = utf8_len(key);
        if !is_blank(value) {
            cost = cost.wrapping_add(utf8_len(value));
        }
        if !password.is_empty() {
            cost = cost.wrapping_add(utf8_len(password).max(PASSWORD_FLOOR));
        }
        cost
    }
}

/// What [`LinksetStore::multi_delete`] answers: the deleted keys and the two
/// `out` parameters of `LinksetDataMultiDelete` (270).
///
/// The pin's returned array is the deleted keys in the order its iteration
/// produced them, which is the store's own key order. `deleted` counts the
/// matching keys the supplied pass released and `not_deleted` the matching keys
/// whose stored password did not match; a key the pattern never matched is
/// counted by neither.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MultiDelete {
    /// The deleted keys, in the store's key order.
    pub keys: Vec<String>,
    /// `deleted` (274, 294).
    pub deleted: i32,
    /// `not_deleted` (275, 298).
    pub not_deleted: i32,
}

/// The root prim's linkset data store.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinksetStore {
    entries: BTreeMap<String, LinksetStoreEntry>,
    bytes_used: i32,
    bytes_free: i32,
}

impl LinksetStore {
    /// `LinksetData()` (30–35): an empty store with the whole account free.
    pub fn new() -> Self {
        Self {
            entries: BTreeMap::new(),
            bytes_used: 0,
            bytes_free: LINKSETDATA_MAX,
        }
    }

    /// `AddOrUpdateLinksetDataKey` (127–157). The order of the four tests is
    /// the pin's and is observable: the full-store test first, then the blank
    /// key, then the stored password, then the unchanged value, and only then
    /// the old cost is removed and the new one charged.
    pub fn add_or_update_key(&mut self, key: &str, value: &str, pass: &str) -> i32 {
        if self.over_limit() {
            return code::NO_MEMORY;
        }
        if is_blank(key) {
            return code::NO_UPDATE;
        }
        if let Some(entry) = self.entries.get(key) {
            if !LinksetStoreEntry::check_password(&entry.password, pass) {
                return code::PROTECTED;
            }
            if entry.value == value {
                return code::NO_UPDATE;
            }
            let old = LinksetStoreEntry::cost(key, &entry.value, &entry.password);
            self.accounting_delta(old.wrapping_neg());
        }
        // The pin replaces the entry and charges the new cost; an update that
        // changes only the password is a change, because the value test above
        // already answered.
        self.entries.insert(
            key.to_owned(),
            LinksetStoreEntry {
                value: value.to_owned(),
                password: pass.to_owned(),
            },
        );
        let cost = LinksetStoreEntry::cost(key, value, pass);
        self.accounting_delta(cost);
        code::OK
    }

    /// `ReadLinksetData` (364–377) with `CheckPasswordAndGetValue` (424–427).
    /// An empty store, an absent key and a password that does not match all
    /// answer the empty string, as the pin's `string.Empty` does.
    pub fn read_key(&self, key: &str, pass: &str) -> &str {
        if self.entries.is_empty() {
            return "";
        }
        match self.entries.get(key) {
            Some(entry) if LinksetStoreEntry::check_password(&entry.password, pass) => &entry.value,
            _ => "",
        }
    }

    /// `Clear` (42–50): every key goes, and the account is put back to a fresh
    /// store. The pin assigns `BytesUsed` and `BytesFree` here rather than
    /// running the accounting delta, which is why a store that
    /// carries `BytesUsed` past [`LINKSETDATA_MAX`] comes back to exactly the
    /// whole account: the recording's `clear-a-full-store` case fills a store to
    /// 131414 used with 0 free and clears it to 0 and 131072.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.bytes_used = 0;
        self.bytes_free = LINKSETDATA_MAX;
    }

    /// `DeleteLinksetDataKey` (170–194). The blank-key test runs before the
    /// store is looked at, so it answers [`delete::NO_KEY`] whether the store is
    /// empty or not; the empty-store test then answers [`delete::NO_KEY`]; then
    /// an absent key answers [`delete::NO_KEY`]; then a stored password that does
    /// not match answers [`delete::PROTECTED`]; and only then is the key removed
    /// and its cost given back, which answers [`delete::REMOVED`].
    ///
    /// An unprotected key is deleted by any supplied pass, because
    /// [`LinksetStoreEntry::check_password`] is true whenever the stored password
    /// is empty. The row's "0, 1 or −1" is [`delete`].
    pub fn delete_key(&mut self, key: &str, pass: &str) -> i32 {
        if is_blank(key) {
            return delete::NO_KEY;
        }
        if self.entries.is_empty() {
            return delete::NO_KEY;
        }
        let Some(entry) = self.entries.get(key) else {
            return delete::NO_KEY;
        };
        if !LinksetStoreEntry::check_password(&entry.password, pass) {
            return delete::PROTECTED;
        }
        let cost = LinksetStoreEntry::cost(key, &entry.value, &entry.password);
        self.entries.remove(key);
        self.accounting_delta(cost.wrapping_neg());
        delete::REMOVED
    }

    /// `GetLinksetDataSubList` (229–243): `start` keys in, `count` keys out, in
    /// the store's key order. An empty store answers no keys, and a `count` below
    /// 1 means every key.
    ///
    /// A negative `start` does not throw. The pin's `Data.Keys.Skip(start)` is
    /// `Enumerable.Skip`, which on .NET 10 returns the whole sequence for a count
    /// at or below zero; `docs/found/Q601.md` records the measurement the row's
    /// "a negative start throws from `Skip`" does not survive.
    pub fn sub_list(&self, start: i32, count: i32) -> Vec<String> {
        if self.entries.is_empty() {
            return Vec::new();
        }
        let take = if count < 1 {
            key_count(self.entries.len())
        } else {
            count
        };
        skip_take(self.entries.keys().map(String::as_str), start, take)
    }

    /// `FindLinksetDataKeys` (205–221): the keys matching `pattern`, from
    /// `start`, `count` of them. A `count` below 1 means every match.
    ///
    /// The pin reads its key list at 207 and builds its `Regex` at 208, so a
    /// pattern it refuses throws even from an empty store, where the other three
    /// pattern methods answer before they build one.
    ///
    /// # Errors
    ///
    /// [`MatchError::Invalid`] with `RegexParseException.Message` for a pattern
    /// the runtime refuses (P4.34, Q322), [`MatchError::Limit`] for a Ferroan
    /// bound, [`MatchError::Unsupported`] for a balancing group, and
    /// [`MatchError::Timeout`] once [`PATTERN_BOUND`]'s deadline passes for the
    /// whole call (section 5 item 15).
    pub fn find_keys(
        &self,
        pattern: &str,
        start: i32,
        count: i32,
    ) -> Result<Vec<String>, MatchError> {
        let prepared = ferroan_regex::prepare_match(pattern)?;
        let all = self.keys().collect::<Vec<_>>();
        let mut clock = MatchClock::new(PATTERN_BOUND);
        let mut matched: Vec<&str> = Vec::new();
        for key in &all {
            if clock.is_match(&prepared, key)? {
                matched.push(key);
            }
        }
        // The pin replaces a `count` below 1 with `all_keys.Count` at 210–211,
        // which is never below the match count, so every match is taken.
        let take = if count < 1 {
            key_count(all.len())
        } else {
            count
        };
        Ok(skip_take(matched.into_iter(), start, take))
    }

    /// `LinksetDataCountMatches` (250–267): how many keys match `pattern`.
    ///
    /// An empty store answers 0 before the `Regex` is built at 257, so a pattern
    /// the pin refuses answers 0 from an empty store and throws from a full one.
    ///
    /// # Errors
    ///
    /// The same as [`LinksetStore::find_keys`], and the same one deadline for the
    /// whole call.
    pub fn count_matches(&self, pattern: &str) -> Result<i32, MatchError> {
        if self.entries.is_empty() {
            return Ok(0);
        }
        let prepared = ferroan_regex::prepare_match(pattern)?;
        let mut clock = MatchClock::new(PATTERN_BOUND);
        let mut count = 0i32;
        for key in self.entries.keys() {
            if clock.is_match(&prepared, key)? {
                count = count.wrapping_add(1);
            }
        }
        Ok(count)
    }

    /// `LinksetDataMultiDelete` (270–305): delete every key matching `pattern`
    /// whose stored password accepts `pass`, and report the deleted keys and both
    /// counts.
    ///
    /// An empty store answers no keys, no deletions and no refusals before the
    /// `Regex` is built at 280, so a pattern the pin refuses answers from an
    /// empty store and throws from a full one, deleting nothing either way. A
    /// matching key whose stored password does not match stays in the store and
    /// is counted in [`MultiDelete::not_deleted`].
    ///
    /// # Errors
    ///
    /// The same as [`LinksetStore::find_keys`]. Any [`MatchError`] raised inside
    /// the key loop abandons the call where the pin cannot — a timeout at
    /// [`PATTERN_BOUND`]'s deadline, or a key past
    /// [`ferroan_regex::SUBJECT_CHAR_LIMIT`] that [`MatchClock::is_match`]
    /// refuses before matching — and the entries deleted before it stay deleted
    /// while the returned [`MultiDelete`] is dropped. The pin's unbounded match
    /// with no subject cap would have deleted every remaining key.
    pub fn multi_delete(&mut self, pattern: &str, pass: &str) -> Result<MultiDelete, MatchError> {
        let mut out = MultiDelete::default();
        if self.entries.is_empty() {
            return Ok(out);
        }
        let prepared = ferroan_regex::prepare_match(pattern)?;
        let mut clock = MatchClock::new(PATTERN_BOUND);
        // The pin takes a copy of the entries at 284 so it can delete as it
        // iterates. The key list is that copy.
        let keys: Vec<String> = self.entries.keys().cloned().collect();
        for key in keys {
            if !clock.is_match(&prepared, &key)? {
                continue;
            }
            let Some(entry) = self.entries.get(&key) else {
                continue;
            };
            if !LinksetStoreEntry::check_password(&entry.password, pass) {
                out.not_deleted = out.not_deleted.wrapping_add(1);
                continue;
            }
            let cost = LinksetStoreEntry::cost(&key, &entry.value, &entry.password);
            self.entries.remove(&key);
            self.accounting_delta(cost.wrapping_neg());
            out.keys.push(key);
            out.deleted = out.deleted.wrapping_add(1);
        }
        Ok(out)
    }

    /// `LinksetDataOverLimit` (307–312): `BytesFree` at or below 0. The test
    /// is `<=`, so a store with exactly one byte free still admits a write.
    pub fn over_limit(&self) -> bool {
        self.bytes_free <= 0
    }

    /// `BytesUsed` (28). The pin does not clamp it, so one write that still
    /// saw a positive `BytesFree` can carry it past [`LINKSETDATA_MAX`].
    pub fn bytes_used(&self) -> i32 {
        self.bytes_used
    }

    /// `BytesFree` (21), clamped at 0 by `LinksetDataAccountingDelta`.
    pub fn bytes_free(&self) -> i32 {
        self.bytes_free
    }

    /// The stored keys, ordinally. The pin's `SortedList` order is cultural
    /// and differs; see the module comment and `docs/found/Q600.md`.
    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.entries.keys().map(String::as_str)
    }

    /// One entry's value and password, for the byte account's readout.
    pub fn get(&self, key: &str) -> Option<(&str, &str)> {
        self.entries
            .get(key)
            .map(|entry| (entry.value.as_str(), entry.password.as_str()))
    }

    /// The store as the region-store payload, which is what the object XML
    /// writer serialises and the existing parser reads back.
    pub fn to_payload(&self) -> payloads::LinksetData {
        payloads::LinksetData {
            entries: Some(
                self.entries
                    .iter()
                    .map(|(key, entry)| payloads::LinksetEntry {
                        key: key.clone(),
                        value: Some(entry.value.clone()),
                        password: Some(entry.password.clone()),
                    })
                    .collect(),
            ),
            bytes_used: self.bytes_used,
            bytes_free: self.bytes_free,
        }
    }

    /// `LinksetDataAccountingDelta` (385–391): add the delta, recompute
    /// `BytesFree` from it, and clamp that at 0. `BytesUsed` itself is not
    /// clamped, which is how one write passes [`LINKSETDATA_MAX`].
    ///
    /// The pin's `int` arithmetic is unchecked and wraps. So is this, and the
    /// overflow is unreachable: a write is refused once `BytesFree` is at or
    /// below 0, so `BytesUsed` only passes [`LINKSETDATA_MAX`] by the cost of
    /// the one entry that carried it there, and a cost is the UTF-8 length of
    /// text the script engine already holds.
    fn accounting_delta(&mut self, delta: i32) {
        self.bytes_used = self.bytes_used.wrapping_add(delta);
        self.bytes_free = LINKSETDATA_MAX.wrapping_sub(self.bytes_used);
        if self.bytes_free < 0 {
            self.bytes_free = 0;
        }
    }
}

impl Default for LinksetStore {
    fn default() -> Self {
        Self::new()
    }
}

/// `string.IsNullOrWhiteSpace` (134, 444, 448): null, empty, or every
/// character Unicode whitespace. A Rust `&str` is never null.
///
/// `char.IsWhiteSpace` and Rust's `char::is_whitespace` answer true for exactly
/// the same 25 code points, dumped from both sides and identical, so `trim` is
/// the pin's predicate and no second one is needed. U+001C–U+001F are not among
/// them: .NET Framework's `Char.IsWhiteSpace` treated them as whitespace and
/// .NET 10's does not, so the pin stores and charges a key built from them
/// rather than refusing it (`docs/found/Q600.md`).
fn is_blank(text: &str) -> bool {
    text.trim().is_empty()
}

/// `Enumerable.Skip(start).Take(count)`, the tail of both
/// `GetLinksetDataSubList` 239 and `FindLinksetDataKeys` 220.
///
/// A `start` at or below zero keeps every key and a `count` at or below zero
/// keeps none, which is what .NET 10's two operators do. Neither throws: the
/// row's claim that a negative start throws from `Skip` is measured false at the
/// pin and recorded in `docs/found/Q601.md`. Both callers have already replaced
/// a `count` below 1 with the whole length, as 210–211 and 236–237 do, so the
/// `count <= 0` branch is what `Take` would answer if one ever reached it.
/// The pin's `Data.Count` and `all_keys.Count` as the `int` its `count` is. A
/// store cannot hold more keys than [`LINKSETDATA_MAX`] bytes, so this is
/// unreachable; the clamp keeps a widened length from wrapping.
fn key_count(length: usize) -> i32 {
    i32::try_from(length).unwrap_or(i32::MAX)
}

fn skip_take<'a>(keys: impl Iterator<Item = &'a str>, start: i32, count: i32) -> Vec<String> {
    if count <= 0 {
        return Vec::new();
    }
    keys.skip(usize::try_from(start).unwrap_or(0))
        .take(usize::try_from(count).unwrap_or(usize::MAX))
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
mod tests;

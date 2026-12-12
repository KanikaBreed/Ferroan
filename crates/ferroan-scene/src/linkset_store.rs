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
//      127–158, `Clear` 42–50, `DeleteLinksetDataKey` 170–195,
//      `FindLinksetDataKeys` 205–221, `GetLinksetDataSubList` 229–243,
//      `LinksetDataCountMatches` 250–268, `LinksetDataMultiDelete` 270–305,
//      `LinksetDataOverLimit` 307–313, `ReadLinksetData` 364–378,
//      `LinksetDataAccountingDelta` 385–392, `CheckPassword` 417–422,
//      `CheckPasswordAndGetValue` 424–427 and `GetCost` 440–461)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// That file is byte-identical at Pin9 41f18f983bb2bfc82e033fed410d361ba57d5aa4
// (git blob bedc85c3254ec682bd6e33be4df4ac9dd3a53da3 at both revisions), so the
// row's "compiled Pin9 call" and this Pin10 port read the same bytes.
// `Clear` 42–50, `DeleteLinksetDataKey` 170–195, `FindLinksetDataKeys`
// 205–221, `GetLinksetDataSubList` 229–243, `LinksetDataCountMatches`
// 250–268 and `LinksetDataMultiDelete` 270–305 belong to P5.49 (Q601);
// `MergeLinksetData` 321–355 is ported here by P5.50 (Q667), as are the two
// column lines that read and write it: `Source/OpenSim.Data.SQLite/
// SQLiteSimulationData.cs` 2391–2394, which writes the `prims.linksetdata`
// cell from `SerializeLinksetData`, and 1952–1958, which loads it back
// through `DeserializeLinksetData`. The object XML element the row also names
// needs no line of its own: `SceneObjectSerializer.cs` 1828–1830 writes it
// from `SceneObjectPart.SerializeLinksetData` 6199–6207 under an
// `IsNullOrWhiteSpace` guard, and `xml.rs` already writes the same document
// under the same guard, so the element and the column carry one text.
// `SerializeLinksetData` 60–67 and `DeserializeLinksetData` 69–115 are the
// existing parser's, in `payloads.rs` and `xml.rs`; the old-format fallback at
// 84–105 was unreachable from a store this crate built, and
// [`LinksetStore::from_column`] is what makes it reachable, because a column
// is a cell another server wrote.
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
//! Nothing in this crate holds a store on a part yet. The rows that wire it
//! are the LLS functions, which call [`LinksetStore::add_or_update_key`] and
//! [`LinksetStore::read_key`] and post `linkset_data` on a 0 (P4.G4.1, Q440,
//! and P4.G4.2, Q441), and the four pattern calls that return an LSL list
//! (P4.G4.3, Q442). The merge and the two column figures are P5.50 (Q667),
//! already ported: [`LinksetStore::merge`], [`LinksetStore::to_column`] and
//! [`LinksetStore::from_column`]. A merge posts no `linkset_data` event: the
//! pin's `MergeLinksetData` 321–355 posts nothing, and the only post in the
//! file is the LLS layer's, on a write that answers 0.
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

use ferroan_regex::{CaseMapping, MatchBound, MatchClock, MatchError};

use crate::payloads::{self, utf8_len};

/// `LinksetData.LINKSETDATA_MAX` (15): the byte account a fresh store opens
/// with, and the figure [`LinksetStore::over_limit`] tests.
pub const LINKSETDATA_MAX: i32 = 131_072;

/// The cost a stored password adds when it is shorter than this
/// (`LinksetDataEntry.GetCost` 456, "For parity, the password adds 32 bytes
/// regardless of the length. See LL caveats").
const PASSWORD_FLOOR: i32 = 32;

/// The most bytes a `prims.linksetdata` cell can carry and still load into a
/// store, under `region.linkset-column-bytes`.
///
/// The pin bounds nothing — `DeserializeLinksetData` 69–115 parses whatever the
/// cell holds — so this is a Ferroan bound on a cell another server wrote, and
/// it is sized above the largest document the pinned writer can produce. The
/// writer's only ceiling is the account: `LinksetDataOverLimit` is tested before
/// every write (131), so a store it maintains carries at most [`LINKSETDATA_MAX`]
/// 131072 accounted bytes plus the cost of the write that crossed the cap, and
/// `GetCost` 440–461 charges that cost in UTF-8 bytes whose length nothing
/// bounds. The account bounds the entry count with it, because every entry needs
/// a non-blank key and a non-blank key costs at least one accounted byte. The
/// serializer writes with default options (65), which turns a one-byte character
/// into `\u00XX`, so an accounted byte becomes at most six serialised bytes, and
/// the syntax around an entry is 29 bytes plus one separator: 30 as the writer
/// spells it with two empty members, 34 with two null members as a deserialized
/// document can carry, both measured on the recorded 207-byte `merge-basic`
/// column, which this arithmetic reproduces byte for byte. A cell is therefore
/// at most forty times the account plus its overshoot — the frame around the
/// entries, `{"Data":{…},"BytesFree":…,"BytesUsed":…}`, is under sixty bytes and
/// sits inside that slack — and eight MiB is exactly sixty-four times 131072:
/// forty of those sixty-four carry the whole account at the worst ratio, and the
/// other twenty-four, exactly 3 MiB, absorb an overshoot of up to about 78,000
/// accounted bytes.
const COLUMN_MAX_BYTES: usize = 8 * 1024 * 1024;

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
///
/// The subject cap is raised above the script engine's default for the same
/// reason: .NET caps no subject, and a key either path can put in a store is
/// a key the pin matches. See [`PATTERN_SUBJECT_UNITS`].
const PATTERN_BOUND: MatchBound = MatchBound {
    id: ferroan_diag::LINKSET_PATTERN_MATCH_TIMEOUT,
    millis: 250,
    route: "linkset.pattern-match",
    subject_units: PATTERN_SUBJECT_UNITS,
    subject_id: ferroan_diag::LINKSET_SUBJECT_UNITS,
    subject_route: "linkset.subject",
};

/// The subject cap [`PATTERN_BOUND`] carries: the largest key either of the
/// two paths that put a key in a store can write, in UTF-16 code units.
///
/// Two paths put a key in a store and the larger of the two decides. A script
/// writes one, and the largest string the script heap holds whole is 524,288
/// UTF-16 code units (`script.parse-source-units`, which `yengine.migrate-string`
/// prices at 2 MiB of heap), so a written key is at most that. A stored column
/// loads one through [`LinksetStore::from_column`], which measures the cell at
/// [`COLUMN_MAX_BYTES`] 8 MiB before it parses it, and a key's UTF-16 code units
/// never exceed its UTF-8 bytes because every character costs at least one of
/// those, so a loaded key is at most 8,388,608 units. Eight MiB is therefore
/// above every key either path can put in a store, and the copy it allows is
/// bounded by the store's own content: one call's subjects are the store's
/// keys, and their total is what the cell bound already bounds.
///
/// It is not above every key the store can hold.
/// [`LinksetStore::add_or_update_key`] tests only [`LinksetStore::over_limit`]
/// and blankness, so one write to an
/// empty store admits a key of any length, and `BytesUsed` is not clamped, so
/// the account bounds the entry count only after the fact. A key past this
/// cap is stored, and then refused by all three pattern calls under
/// `ferroan_diag::LINKSET_SUBJECT_UNITS` where the pin matches it. That
/// divergence is recorded in `docs/found/Q601.md` and held by
/// `a_key_past_the_linkset_subject_cap_leaves_the_store_whole`.
const PATTERN_SUBJECT_UNITS: u32 = COLUMN_MAX_BYTES as u32;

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
    /// `LinksetDataEntry.CheckPassword` (417–422). A comment above that line
    /// in the pin says an unprotected value is still protected when a pass is
    /// supplied; the code returns true whenever the stored password is empty,
    /// whatever the supplied pass is, and this port keeps the code.
    pub fn check_password(password: &str, pass: &str) -> bool {
        password.is_empty() || password == pass
    }

    /// `LinksetDataEntry.GetCost` (440–461): the UTF-8 length of `key`, plus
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

    /// `AddOrUpdateLinksetDataKey` (127–158). The order of the four tests is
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

    /// `MergeLinksetData` (321–355): take the incoming store's entries into
    /// this one, this store's own key winning, and then clear the incoming
    /// store whole.
    ///
    /// Four things the pin does here are load-bearing and easy to lose. The
    /// copy `break`s at the cap rather than continuing (340–341), so a source
    /// holding keys past the first that does not fit loses all of them. The
    /// blank-key and already-present tests run *before* the cap test
    /// (332–337), so a source of nothing but those two keys never stops the
    /// copy and never reaches the test at all. The clear (349–353) empties the
    /// incoming store whether or not the copy visited it, and resets its
    /// account to the fresh figures instead of recomputing what it held —
    /// section 5 item 17 of the plan, decided by the maintainer on 10 December
    /// 2026: match the pin and record the loss. And the entry is cloned (343),
    /// so the two stores share nothing afterwards.
    ///
    /// The pin's null guard at 324–325 has no counterpart here. A Rust
    /// `&mut LinksetStore` is never null, and the figure that decides whether
    /// there is a store to merge at all is the caller's:
    /// `payloads::merge_linkset_data` ports `SceneObjectGroup.LinkPartsToGroup`
    /// 4335–4350, which tests `is not null` and `Count() > 0` before it calls
    /// this and clones when the root has no store.
    ///
    /// The pin walks the incoming `SortedList` in its cultural key order and
    /// this store walks a [`BTreeMap`] ordinally (the module comment). Where
    /// the two orders differ *and* the cap bites inside the source, the two
    /// sides copy different keys. [`docs/found/Q667.md`](../../../docs/found/Q667.md)
    /// records the measurement, and every recorded merge case builds a source
    /// whose two orders coincide, which the `source_order` field of the
    /// recording proves rather than assumes.
    pub fn merge(&mut self, other: &mut LinksetStore) {
        // 329: the incoming store's entries. Taking them is also the 350
        // `Data.Clear()`, so the keys the copy never visited go with them.
        let incoming = std::mem::take(&mut other.entries);
        for (key, entry) in incoming {
            // 331–333: "Shouldn't happen but we wont add invalid kvps".
            if is_blank(&key) {
                continue;
            }
            // 335–337: "If its already present skip it" — this key wins.
            if self.entries.contains_key(&key) {
                continue;
            }
            // 339–341: "Do we have space for another entry?" A break, not a
            // continue, and tested after the two skips above.
            if self.over_limit() {
                break;
            }
            // 343–346. The pin clones the entry, inserts it and then charges
            // `val.GetCost(kvp.Key)`; `GetCost` reads only the key and the
            // entry, so charging the same figures before the move is the same
            // account, and the move carries the clone's guarantee.
            let cost = LinksetStoreEntry::cost(&key, &entry.value, &entry.password);
            self.entries.insert(key, entry);
            self.accounting_delta(cost);
        }
        // 349–353: the incoming store's account is reset to a fresh store's
        // figures, not recomputed from what it held. `entries` is already the
        // empty map `Data.Clear()` leaves behind.
        other.bytes_used = 0;
        other.bytes_free = LINKSETDATA_MAX;
    }

    /// `ReadLinksetData` (364–378) with `CheckPasswordAndGetValue` (424–427).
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

    /// `DeleteLinksetDataKey` (170–195). The blank-key test runs before the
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
        let prepared = ferroan_regex::prepare_match_with(pattern, CaseMapping::Invariant)?;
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

    /// `LinksetDataCountMatches` (250–268): how many keys match `pattern`.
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
        let prepared = ferroan_regex::prepare_match_with(pattern, CaseMapping::Invariant)?;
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
    /// The same as [`LinksetStore::find_keys`]. A [`MatchError`] raised while
    /// the keys are matched abandons the call before any deletion, so the store
    /// is exactly as it was and the returned [`MultiDelete`] is dropped. The
    /// pin raises nothing here — its match is unbounded and its subject is
    /// uncapped — and would have deleted every matching key and answered a
    /// list, so the divergence is an error where the pin answers, not a half
    /// finished delete. Only a timeout at [`PATTERN_BOUND`]'s deadline can
    /// reach it for a key either path can put in a store: no such key passes
    /// [`PATTERN_SUBJECT_UNITS`]. A key written past that cap directly
    /// reports `linkset.subject-units` instead.
    pub fn multi_delete(&mut self, pattern: &str, pass: &str) -> Result<MultiDelete, MatchError> {
        let mut out = MultiDelete::default();
        if self.entries.is_empty() {
            return Ok(out);
        }
        let prepared = ferroan_regex::prepare_match_with(pattern, CaseMapping::Invariant)?;
        let mut clock = MatchClock::new(PATTERN_BOUND);
        // The pin takes a copy of the entries at 284 so it can delete as it
        // iterates, and it can never stop part way. Ferroan's match can, so
        // every key is matched first and the deletions run afterwards: a match
        // does not depend on an earlier deletion, so the answer is the pin's,
        // and an error then leaves the store untouched instead of half-deleted
        // with the report dropped.
        let keys: Vec<String> = self.entries.keys().cloned().collect();
        let mut matched: Vec<String> = Vec::new();
        for key in &keys {
            if clock.is_match(&prepared, key)? {
                matched.push(key.clone());
            }
        }
        for key in matched {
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

    /// `LinksetDataOverLimit` (307–313): `BytesFree` at or below 0. The test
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

    /// `SQLiteSimulationData.cs` 2391–2394: the text the `prims.linksetdata`
    /// cell carries for this store, or [`None`] where the pin writes NULL.
    ///
    /// The pin writes NULL when the part's store is null, and
    /// `SerializeLinksetData` 60–67 answers null for an empty store, so an
    /// empty store writes NULL as well. The document is the one
    /// [`LinksetStore::to_payload`] feeds the object XML writer, which Q600
    /// compared byte for byte against the pin's serializer, so the column and
    /// the `LinksetData` element carry one text and neither side re-derives
    /// it.
    pub fn to_column(&self) -> Option<String> {
        crate::xml::linkset_json(&self.to_payload())
    }

    /// `SQLiteSimulationData.cs` 1952–1958: the store a column's text loads
    /// into, or [`None`] where the cell is NULL, whitespace, or a document the
    /// pin's own `DeserializeLinksetData` 69–115 would have answered null for.
    ///
    /// A column is a cell another server wrote, so this is outside input and
    /// the cell's length is measured before it is parsed: the parse below
    /// allocates a map entry per document member, and every member costs at
    /// least a byte of key and 30 bytes of syntax, so a byte bound bounds the
    /// entry count with it. A cell past [`COLUMN_MAX_BYTES`] reports through
    /// `region.linkset-column-bytes` and answers [`None`], which the caller
    /// reads as the pin answers a NULL cell. The pin bounds nothing, and the
    /// reader this cell already goes through in
    /// `crates/ferroan-scene/src/objects.rs` (`optional_text`) puts no cap on
    /// it either, so this bound is Ferroan's own and is recorded in
    /// [the limits](../../../docs/LIMITS.md).
    ///
    /// Three figures of the pin are kept as it reads them. `BytesUsed` and
    /// `BytesFree` come out of the document verbatim, so a store that ran past
    /// [`LINKSETDATA_MAX`] loads with the account it saved rather than a
    /// recomputed one. A blank key in such a document is kept, because the
    /// pin's deserialiser keeps it and `GetCost` 444 charges it nothing. And
    /// the old-format fallback — a document with no `BytesUsed`, which
    /// `payloads`' `linkset_fallback` answers by charging every entry and
    /// leaving `BytesFree` unclamped exactly as 104 does — is reachable here,
    /// though no store this crate builds can produce one.
    ///
    /// A document that carries `BytesUsed` but no `BytesFree` reads here as
    /// the whole account free, and that is the pin's figure too: the public
    /// parameterless constructor 30–35 sets `BytesFree = LINKSETDATA_MAX`,
    /// `DeserializeLinksetData` 77 deserialises through it, and
    /// System.Text.Json leaves a property the document does not carry alone,
    /// so the constructor's default survives and `LinksetDataOverLimit`
    /// 307–312, `BytesFree <= 0`, answers false on both sides. `payloads`'
    /// `linkset_record` 803–806 answers `LINKSET_MAX` for the missing
    /// property, matching it; the fixture's `load-bytes-used-only` case
    /// records the pin's verdict on such a document, and a reader answering 0
    /// would diverge from it. [D195](../../../docs/DECISIONS.md) claimed the
    /// opposite and was withdrawn when the compiled pin measured it. No
    /// server's serializer writes such a document.
    ///
    /// A null `Value` or `Password` loads as the empty string. The pin's two
    /// properties are nullable and keep the null, and that changes no figure:
    /// `GetCost` charges a null value nothing and a null password nothing, and
    /// `CheckPassword` 421 answers true for a null stored password whatever
    /// pass is supplied. Only re-saving such a document would differ, writing
    /// `""` where the pin wrote `null`, and neither the pin's own writer nor
    /// the LLS layer produces a null.
    pub fn from_column(text: &str) -> Option<LinksetStore> {
        // Measured before the text is parsed, and it bounds the entry count
        // with it: every document member costs at least a byte of key and 30
        // bytes of syntax.
        if text.len() > COLUMN_MAX_BYTES {
            ferroan_diag::refuse(
                ferroan_diag::REGION_LINKSET_COLUMN_BYTES,
                ferroan_diag::Kind::Hard,
                COLUMN_MAX_BYTES as u64,
                text.len() as u64,
                "linkset",
            );
            return None;
        }
        let payload = payloads::parse_linkset(text)?;
        // `Data` null: the pin hands back a store whose `Data` is null and
        // throws on the first read of it, which no column this crate wrote
        // holds. `parse_linkset` answers that document as `entries: None`.
        let entries = payload.entries?;
        let mut store = LinksetStore {
            entries: BTreeMap::new(),
            bytes_used: payload.bytes_used,
            bytes_free: payload.bytes_free,
        };
        for entry in entries {
            store.entries.insert(
                entry.key,
                LinksetStoreEntry {
                    value: entry.value.unwrap_or_default(),
                    password: entry.password.unwrap_or_default(),
                },
            );
        }
        Some(store)
    }

    /// `LinksetDataAccountingDelta` (385–392): add the delta, recompute
    /// `BytesFree` from it, and clamp that at 0. `BytesUsed` itself is not
    /// clamped, which is how one write passes [`LINKSETDATA_MAX`].
    ///
    /// The pin's `int` arithmetic is unchecked and wraps. So is this. On a
    /// store the writer maintains the wrap past [`LINKSETDATA_MAX`] is one
    /// entry's cost deep: a write is refused once `BytesFree` is at or below
    /// 0, so `BytesUsed` only passes the maximum by the cost of the one entry
    /// that carried it there, and a cost is the UTF-8 length of text the
    /// script engine already holds. A cell [`from_column`] loads can carry an
    /// account no writer produced, and a charge onto it wraps negative the
    /// way the pin's does; `write-onto-corrupted-account` in the fixture
    /// records both figures.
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

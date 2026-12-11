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
//   Source/OpenSim.Framework.Serialization/External/OspResolver.cs
//     (ResolveOspa 106-140, ResolveOspaName 162-203)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! OpenSim Profile Anchor resolution for the item creator, as
//! `OspResolver.ResolveOspa` runs it during an IAR load.
//!
//! A creator id that does not start with `ospa:` resolves to the zero id. An
//! `ospa:` string is `|`-separated `key=value` tuples; the first `n` tuple
//! decides, and its name splits at the first space into the account names that
//! `GetUserAccount` queries. The pin's temporary-profile branch is commented
//! out, so an unknown name resolves to the zero id. A null creator id throws
//! the null-reference message where `ospa.StartsWith` throws, and the load
//! fails with it.
//!
//! The two warnings the pin logs carry text this port does not bound at the
//! pin: each embeds the creator string the archive member carried, so the text
//! one item retains grows with the square of that string's component count.
//! [`MAX_OSPA_NOTICE_BYTES`] is the byte ceiling on what one load keeps, and
//! its row in `docs/LIMITS.md` records the deviation.

use ferroan_diag::{IAR_OSPA_NOTICE_BYTES, Kind, drop_bound};
use uuid::Uuid;

use super::{IarAccounts, LoadError, Notice};

/// `OSPA_PREFIX`.
const PREFIX: &str = "ospa:";
/// `OSPA_NAME_KEY`.
const NAME_KEY: &str = "n";
/// `OSPA_PAIR_SEPARATOR`.
const PAIR_SEPARATOR: char = '=';
/// `OSPA_TUPLE_SEPARATOR`.
const TUPLE_SEPARATOR: char = '|';
/// `OSPA_NAME_VALUE_SEPARATOR`.
const NAME_VALUE_SEPARATOR: char = ' ';
/// The null-reference message the pin's `ospa.StartsWith` throws for a null
/// creator id.
const NULL_REFERENCE: &str = "Object reference not set to an instance of an object.";
/// The fixed parts of the pin's non-tuple warning (`OspResolver.cs` 129), which
/// embeds the component and then the whole OSPA string. Splitting the text this
/// way is what lets a warning be counted before it is formatted.
const NON_TUPLE_HEAD: &str = "[OSP RESOLVER]: Ignoring non-tuple component ";
/// The fixed parts of the pin's non-tuple warning, after the component.
const NON_TUPLE_TAIL: &str = " in OSPA ";
/// The fixed part of the pin's unseparated-name warning (`OspResolver.cs` 171).
const UNSEPARATED_HEAD: &str = "[OSP RESOLVER]: Ignoring unseparated name ";
/// The route name the OSPA readout carries: the walk's other readouts —
/// `refuse_load`'s refusals and the tar `Caps` — report under `iar`, and
/// this one joins them, so one feature reports one route.
const ROUTE: &str = "iar";
/// The bytes of OSPA warnings one load retains (`iar.ospa-notice-bytes`).
///
/// The pin logs every component with no `=` carrying the whole OSPA string, so
/// the text one item retains is the square of that string's component count.
/// `iar.member-bytes` bounds the member and not the product, and the two
/// placement caps bound the folders and items a load places and not the
/// notices they produce. The ceiling is on one load's retention across every
/// item, so neither factor can multiply into it. 1 MiB is above every OSPA the
/// fixture reaches — the pin writes `ospa:n=First Last` (`OspResolver.cs` 89)
/// and resolves on its first tuple, logging nothing — and far above any
/// archive a grid produces, while bounding the retention to 1 MiB whatever the
/// member holds.
pub(super) const MAX_OSPA_NOTICE_BYTES: u64 = 1_048_576;

/// The OSPA warnings one load has retained, in bytes, and whether its first
/// crossing has been reported. One [`super::load::State`] holds one, so the
/// ceiling is on the whole load's retention and not on one item's.
#[derive(Default)]
pub(super) struct OspaNotices {
    spent: u64,
    reported: bool,
}

impl OspaNotices {
    /// Charge `bytes`, the exact length of the warning the pin would log, and
    /// answer whether the load may keep it.
    ///
    /// A warning past the ceiling is never formatted: the charge is counted
    /// from the two lengths the pin's text embeds, so nothing is copied for a
    /// warning the load drops. The first crossing reports once and the rest of
    /// the load's OSPA warnings are then dropped without a second report, as
    /// `ossl.list-entries` reports one line once and breaks out of it. The
    /// resolution carries on either way: the ceiling bounds what is kept and
    /// not what is read, so the `n` tuple still decides the creator and the
    /// item is still placed as the pin places it.
    fn charge(&mut self, bytes: u64) -> bool {
        let total = self.spent.saturating_add(bytes);
        if self.reported || total > MAX_OSPA_NOTICE_BYTES {
            if !self.reported {
                self.reported = true;
                drop_bound(
                    IAR_OSPA_NOTICE_BYTES,
                    Kind::Soft,
                    MAX_OSPA_NOTICE_BYTES,
                    total,
                    ROUTE,
                );
            }
            return false;
        }
        self.spent = total;
        true
    }
}

/// The byte length of the pin's non-tuple warning for these two texts: its
/// fixed parts, the component and the whole OSPA string it embeds. UTF-8
/// concatenation adds, so this is the formatted message's exact length.
fn non_tuple_bytes(tuple: &str, ospa: &str) -> u64 {
    let len = NON_TUPLE_HEAD.len() + tuple.len() + NON_TUPLE_TAIL.len() + ospa.len();
    u64::try_from(len).unwrap_or(u64::MAX)
}

/// The byte length of the pin's unseparated-name warning for this name.
fn unseparated_bytes(name: &str) -> u64 {
    let len = UNSEPARATED_HEAD.len() + name.len();
    u64::try_from(len).unwrap_or(u64::MAX)
}

/// `ResolveOspa`: the account id a creator string resolves to, or the zero id.
/// `budget` is the load's ceiling on the warnings this keeps.
pub(super) fn resolve_ospa(
    ospa: Option<&str>,
    accounts: &mut impl IarAccounts,
    notices: &mut Vec<Notice>,
    budget: &mut OspaNotices,
) -> Result<Uuid, LoadError> {
    let Some(ospa) = ospa else {
        return Err(LoadError::new(NULL_REFERENCE));
    };
    if !ospa.starts_with(PREFIX) {
        return Ok(Uuid::nil());
    }
    let meat = &ospa[PREFIX.len()..];
    for tuple in meat.split(TUPLE_SEPARATOR) {
        let Some(index) = tuple.find(PAIR_SEPARATOR) else {
            if budget.charge(non_tuple_bytes(tuple, ospa)) {
                notices.push(Notice::warning(format!(
                    "{NON_TUPLE_HEAD}{tuple}{NON_TUPLE_TAIL}{ospa}"
                )));
            }
            continue;
        };
        // `tuple.Remove(index).Trim()` and `tuple.Substring(index + 1).Trim()`.
        let key = tuple[..index].trim();
        let value = tuple[index + PAIR_SEPARATOR.len_utf8()..].trim();
        if key == NAME_KEY {
            return resolve_ospa_name(value, accounts, notices, budget);
        }
    }
    Ok(Uuid::nil())
}

/// `ResolveOspaName`: the account the name's first and last part resolve to,
/// or the zero id. A name with no space is a warning and the zero id; the
/// temporary-profile branch that would have hashed the name is commented out
/// in the pin, so `HashName` and its MD5 never run on a load.
fn resolve_ospa_name(
    name: &str,
    accounts: &mut impl IarAccounts,
    notices: &mut Vec<Notice>,
    budget: &mut OspaNotices,
) -> Result<Uuid, LoadError> {
    let Some(index) = name.find(NAME_VALUE_SEPARATOR) else {
        if budget.charge(unseparated_bytes(name)) {
            notices.push(Notice::warning(format!("{UNSEPARATED_HEAD}{name}")));
        }
        return Ok(Uuid::nil());
    };
    let first = name[..index].trim_end();
    let last = name[index + NAME_VALUE_SEPARATOR.len_utf8()..].trim_start();
    Ok(accounts
        .get_user_by_name(first, last)
        .map(|account| account.id)
        .unwrap_or(Uuid::nil()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::iar::testrig::{LIMIT_TEST, TestAccounts, limit_hits};
    use crate::iar::{IarUser, Level};
    use std::sync::{Arc, Mutex};

    fn accounts(users: Vec<IarUser>) -> TestAccounts {
        TestAccounts::new(users, Vec::new())
    }

    fn budget() -> OspaNotices {
        OspaNotices::default()
    }

    fn hits(id: &str) -> u64 {
        limit_hits(id, "drop")
    }

    /// The bytes the notices retain, which is what the ceiling bounds.
    fn retained(notices: &[Notice]) -> usize {
        notices.iter().map(|notice| notice.message.len()).sum()
    }

    #[test]
    fn a_plain_uuid_or_garbage_creator_resolves_to_zero() {
        let mut notices = Vec::new();
        let id = Uuid::parse_str("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa").unwrap();
        assert_eq!(
            resolve_ospa(
                Some(&id.to_string()),
                &mut accounts(Vec::new()),
                &mut notices,
                &mut budget()
            )
            .unwrap(),
            Uuid::nil()
        );
        assert!(notices.is_empty());
    }

    #[test]
    fn a_null_creator_throws_the_null_reference_message() {
        let error = resolve_ospa(
            None,
            &mut accounts(Vec::new()),
            &mut Vec::new(),
            &mut budget(),
        )
        .unwrap_err();
        assert_eq!(error.message, NULL_REFERENCE);
    }

    #[test]
    fn the_first_n_tuple_wins_and_other_components_warn() {
        let found = Uuid::parse_str("bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb").unwrap();
        let mut notices = Vec::new();
        let users = vec![IarUser {
            id: found,
            first: "First".to_owned(),
            last: "Last".to_owned(),
        }];
        let resolved = resolve_ospa(
            Some("ospa:x=1|n=First Last|n=Other Name"),
            &mut accounts(users),
            &mut notices,
            &mut budget(),
        )
        .unwrap();
        assert_eq!(resolved, found);
        assert!(notices.is_empty());

        let mut notices = Vec::new();
        let resolved = resolve_ospa(
            Some("ospa:garbage|n=First Last"),
            &mut accounts(Vec::new()),
            &mut notices,
            &mut budget(),
        )
        .unwrap();
        assert_eq!(resolved, Uuid::nil());
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0].level, Level::Warning);
        assert_eq!(
            notices[0].message,
            "[OSP RESOLVER]: Ignoring non-tuple component garbage in OSPA ospa:garbage|n=First Last"
        );
    }

    #[test]
    fn an_unseparated_name_warns_and_resolves_to_zero() {
        let mut notices = Vec::new();
        let resolved = resolve_ospa(
            Some("ospa:n=FirstOnly"),
            &mut accounts(Vec::new()),
            &mut notices,
            &mut budget(),
        )
        .unwrap();
        assert_eq!(resolved, Uuid::nil());
        assert_eq!(
            notices[0].message,
            "[OSP RESOLVER]: Ignoring unseparated name FirstOnly"
        );
    }

    #[test]
    fn the_name_trims_at_the_first_space_only() {
        let found = Uuid::parse_str("cccccccc-cccc-4ccc-8ccc-cccccccccccc").unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let mut notices = Vec::new();
        let users = vec![IarUser {
            id: found,
            first: "Van".to_owned(),
            last: "der Berg".to_owned(),
        }];
        let mut counting = CountingAccounts {
            inner: accounts(users),
            seen: seen.clone(),
        };
        let resolved = resolve_ospa(
            Some("ospa:n=  Van   der Berg  "),
            &mut counting,
            &mut notices,
            &mut budget(),
        )
        .unwrap();
        assert_eq!(resolved, found);
        let seen = seen.lock().unwrap();
        // `TrimEnd` on the first part and `TrimStart` on the last: the inner
        // spaces stay.
        assert_eq!(seen.as_slice(), ["Van", "der Berg"]);
    }

    /// The charge is the formatted message's exact length, counted from the two
    /// texts the pin's format string embeds. Change either the message text or
    /// the constants it is split into and this goes red, which is what makes
    /// the charge sound: a warning is refused on a number that is not an
    /// estimate of its own size.
    #[test]
    fn the_charge_is_the_formatted_message_length() {
        for (tuple, ospa) in [
            ("garbage", "ospa:garbage|n=First Last"),
            ("", "ospa:|"),
            ("x", "ospa:x"),
            ("ünïcode", "ospa:ünïcode|n=Üni Code"),
        ] {
            let message = format!("{NON_TUPLE_HEAD}{tuple}{NON_TUPLE_TAIL}{ospa}");
            assert_eq!(
                non_tuple_bytes(tuple, ospa) as usize,
                message.len(),
                "non-tuple charge for {tuple:?}"
            );
            let expected =
                format!("[OSP RESOLVER]: Ignoring non-tuple component {tuple} in OSPA {ospa}");
            assert_eq!(message, expected);
        }
        for name in ["FirstOnly", "", "ünïcode", "a b"] {
            let message = format!("{UNSEPARATED_HEAD}{name}");
            assert_eq!(
                unseparated_bytes(name) as usize,
                message.len(),
                "unseparated charge for {name:?}"
            );
            assert_eq!(
                message,
                format!("[OSP RESOLVER]: Ignoring unseparated name {name}")
            );
        }
    }

    /// The ceiling bounds what one item retains, and the resolution is the
    /// pin's regardless: the `n` tuple still decides the creator after the
    /// components the ceiling dropped. An 8,208-byte OSPA of 4,096 components
    /// retains 4,096 warnings each carrying that whole string without the
    /// ceiling — 33,620,992 bytes — and the retained text stays under 1 MiB
    /// with it.
    #[test]
    fn the_ceiling_bounds_what_one_ospa_retains() {
        let _guard = LIMIT_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let found = Uuid::parse_str("dddddddd-dddd-4ddd-8ddd-dddddddddddd").unwrap();
        let users = vec![IarUser {
            id: found,
            first: "First".to_owned(),
            last: "Last".to_owned(),
        }];
        // 4,096 components of one byte each, then the name tuple.
        let ospa = format!("ospa:{}|n=First Last", "x|".repeat(4_095));
        let before = hits(IAR_OSPA_NOTICE_BYTES);
        let mut notices = Vec::new();
        let resolved = resolve_ospa(
            Some(&ospa),
            &mut accounts(users),
            &mut notices,
            &mut budget(),
        )
        .unwrap();
        // The square the ceiling refuses: without it every component with no
        // `=` would retain a warning carrying the whole string.
        let logged = ospa[PREFIX.len()..]
            .split(TUPLE_SEPARATOR)
            .filter(|tuple| !tuple.contains(PAIR_SEPARATOR))
            .count();
        let unbounded = logged * ospa.len();
        assert!(
            unbounded > 16 * 1024 * 1024,
            "the case no longer reaches the square: {unbounded}"
        );
        assert_eq!(resolved, found, "the ceiling changed the resolution");
        assert_eq!(hits(IAR_OSPA_NOTICE_BYTES), before + 1);
        assert!(
            retained(&notices) <= MAX_OSPA_NOTICE_BYTES as usize,
            "one OSPA retained {} of the {} bytes the string would carry",
            retained(&notices),
            unbounded
        );
        assert!(
            notices.len() < logged,
            "every one of the {logged} components was retained"
        );
        // The first retained warning is the pin's text, unchanged.
        assert_eq!(
            notices[0].message,
            format!("[OSP RESOLVER]: Ignoring non-tuple component x in OSPA {ospa}")
        );
    }

    /// The ceiling is one load's, not one item's: a second walk whose own
    /// warnings would fit alone is dropped once the first has spent the budget.
    /// An implementation that charged per call passes its own case and fails
    /// this one.
    #[test]
    fn the_ceiling_is_one_load_not_one_item() {
        let _guard = LIMIT_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let mut budget = budget();
        let mut first = Vec::new();
        // Spend the whole ceiling on one walk's warnings.
        let ospa = format!("ospa:{}|n=First Only", "y|".repeat(1_024));
        for _ in 0..16 {
            resolve_ospa(
                Some(&ospa),
                &mut accounts(Vec::new()),
                &mut first,
                &mut budget,
            )
            .unwrap();
        }
        // Sixteen walks of 1,024 components each would retain 16,384 warnings;
        // the ceiling stops them inside the first few walks.
        assert!(
            retained(&first) > 0 && retained(&first) <= MAX_OSPA_NOTICE_BYTES as usize,
            "the retained text is {} bytes",
            retained(&first)
        );
        assert!(first.len() < 16 * 1_024, "every component was retained");
        // A second walk whose own warning is far inside the ceiling.
        let mut second = Vec::new();
        resolve_ospa(
            Some("ospa:garbage|n=First Last"),
            &mut accounts(Vec::new()),
            &mut second,
            &mut budget,
        )
        .unwrap();
        assert!(
            second.is_empty(),
            "a walk that began under the ceiling kept its warning"
        );
    }

    /// The unseparated-name warning is charged against the same ceiling: it
    /// embeds the tuple's whole value, and one walk emits at most one, so the
    /// bound that stops the square also stops a load of many such items.
    #[test]
    fn the_unseparated_name_warning_is_charged() {
        let _guard = LIMIT_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let mut budget = budget();
        let name = "z".repeat(MAX_OSPA_NOTICE_BYTES as usize);
        let mut notices = Vec::new();
        let resolved = resolve_ospa(
            Some(&format!("ospa:n={name}")),
            &mut accounts(Vec::new()),
            &mut notices,
            &mut budget,
        )
        .unwrap();
        assert_eq!(resolved, Uuid::nil());
        assert!(notices.is_empty(), "an over-long name was retained");
        assert_eq!(budget.spent, 0);
    }

    struct CountingAccounts {
        inner: TestAccounts,
        seen: Arc<Mutex<Vec<String>>>,
    }

    impl IarAccounts for CountingAccounts {
        fn get_user_by_name(&mut self, first: &str, last: &str) -> Option<IarUser> {
            self.seen
                .lock()
                .unwrap()
                .extend([first.to_owned(), last.to_owned()]);
            self.inner.get_user_by_name(first, last)
        }
        fn authenticate(&mut self, id: Uuid, encpass: &str) -> Result<String, String> {
            self.inner.authenticate(id, encpass)
        }
    }
}

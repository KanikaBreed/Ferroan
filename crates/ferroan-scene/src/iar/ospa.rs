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

/// `ResolveOspa`: the account id a creator string resolves to, or the zero id.
pub(super) fn resolve_ospa(
    ospa: Option<&str>,
    accounts: &mut impl IarAccounts,
    notices: &mut Vec<Notice>,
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
            notices.push(Notice::warning(format!(
                "[OSP RESOLVER]: Ignoring non-tuple component {tuple} in OSPA {ospa}"
            )));
            continue;
        };
        // `tuple.Remove(index).Trim()` and `tuple.Substring(index + 1).Trim()`.
        let key = tuple[..index].trim();
        let value = tuple[index + PAIR_SEPARATOR.len_utf8()..].trim();
        if key == NAME_KEY {
            return resolve_ospa_name(value, accounts, notices);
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
) -> Result<Uuid, LoadError> {
    let Some(index) = name.find(NAME_VALUE_SEPARATOR) else {
        notices.push(Notice::warning(format!(
            "[OSP RESOLVER]: Ignoring unseparated name {name}"
        )));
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
    use crate::iar::testrig::TestAccounts;
    use crate::iar::{IarUser, Level};
    use std::sync::{Arc, Mutex};

    fn accounts(users: Vec<IarUser>) -> TestAccounts {
        TestAccounts::new(users, Vec::new())
    }

    #[test]
    fn a_plain_uuid_or_garbage_creator_resolves_to_zero() {
        let mut notices = Vec::new();
        let id = Uuid::parse_str("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa").unwrap();
        assert_eq!(
            resolve_ospa(
                Some(&id.to_string()),
                &mut accounts(Vec::new()),
                &mut notices
            )
            .unwrap(),
            Uuid::nil()
        );
        assert!(notices.is_empty());
    }

    #[test]
    fn a_null_creator_throws_the_null_reference_message() {
        let error = resolve_ospa(None, &mut accounts(Vec::new()), &mut Vec::new()).unwrap_err();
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
        )
        .unwrap();
        assert_eq!(resolved, found);
        assert!(notices.is_empty());

        let mut notices = Vec::new();
        let resolved = resolve_ospa(
            Some("ospa:garbage|n=First Last"),
            &mut accounts(Vec::new()),
            &mut notices,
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
        )
        .unwrap();
        assert_eq!(resolved, found);
        let seen = seen.lock().unwrap();
        // `TrimEnd` on the first part and `TrimStart` on the last: the inner
        // spaces stay.
        assert_eq!(seen.as_slice(), ["Van", "der Berg"]);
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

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
//   Source/OpenSim.Region.CoreModules/World/Archiver/ArchiveReadRequest.cs
//     (ResolveUserUuid, ResolveGroupUuid, ResolveUserAliasOrDefault, AddCreatorUser)
//   Source/OpenSim.Region.CoreModules/Framework/UserManagement/UserManagementModule.cs
//     (AddCreatorUser, GetUser)
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! The region's `OwnerLookups`: the account service, the groups connector,
//! the remote alias connector, and the creator-name cache `UUIDNameReply` reads.

use std::future::Future;

use ferroan_client::RegionNames;
use ferroan_scene::oar_owners::OwnerLookups;
use uuid::Uuid;

use crate::alias::AliasClient;
use crate::config::RegionConfig;
use crate::groups::GroupsClient;
use crate::names::{GridHome, creator_user};

/// One region's answers for an OAR load. Clones share the name cache.
#[derive(Clone)]
pub struct RegionOwners {
    account_uri: String,
    scope: Uuid,
    groups: GroupsClient,
    alias: AliasClient,
    home: GridHome,
    names: RegionNames,
}

impl RegionOwners {
    pub fn new(config: &RegionConfig, names: RegionNames) -> Self {
        Self {
            account_uri: config.user_account_server_uri.clone(),
            scope: config.scope_id,
            groups: config.groups.clone(),
            alias: config.alias.clone(),
            home: config.grid_home.clone(),
            names,
        }
    }

    /// The remote alias connector is the one this region registered.
    pub fn alias_enabled(&self) -> bool {
        self.alias.enabled()
    }
}

/// `AddCreatorUser`: parse `creator_data` and insert it when the cache has no
/// entry for `id`.
pub fn cache_creator(home: &GridHome, names: &RegionNames, id: Uuid, creator_data: &str) {
    let Some(user) = creator_user(home, creator_data) else {
        return;
    };
    names.add_creator(id, user.name, user.tried, user.unknown, user.local);
}

impl OwnerLookups for RegionOwners {
    fn user_exists(&mut self, id: Uuid) -> impl Future<Output = bool> + Send {
        let uri = self.account_uri.clone();
        let scope = self.scope;
        async move { crate::grid::user_exists(&uri, scope, id).await }
    }

    fn group_exists(&mut self, id: Uuid) -> impl Future<Output = bool> + Send {
        let groups = self.groups.clone();
        async move { groups.group_exists(id).await }
    }

    fn alias_user(&mut self, alias: Uuid) -> impl Future<Output = Option<Uuid>> + Send {
        let client = self.alias.clone();
        async move { client.user_for_alias(alias).await }
    }

    fn add_creator_user(&mut self, id: Uuid, creator_data: &str) {
        cache_creator(&self.home, &self.names, id, creator_data);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferroan_client::{NameFuture, NameSource, UserName};
    use ferroan_config::Config;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Scripted {
        home: GridHome,
        account: Option<UserName>,
        grid_user: Option<String>,
        accounts: AtomicUsize,
        grids: AtomicUsize,
    }

    impl NameSource for Scripted {
        fn account(&self, _id: Uuid) -> NameFuture {
            self.accounts.fetch_add(1, Ordering::SeqCst);
            let found = self.account.clone();
            Box::pin(async move { found })
        }

        fn grid_user(&self, _id: Uuid) -> NameFuture {
            self.grids.fetch_add(1, Ordering::SeqCst);
            let home = self.home.clone();
            let stored = self.grid_user.clone();
            Box::pin(async move { stored.and_then(|user| home.name_from(&user)) })
        }
    }

    fn home_of(gatekeeper: &str) -> GridHome {
        let config =
            Config::parse(&format!("[Hypergrid]\nGatekeeperURI = {gatekeeper}\n")).unwrap();
        GridHome::from_config(&config, "http://127.0.0.1:9000/")
    }

    #[tokio::test]
    async fn loaded_creator_names_match_the_pin9_module() {
        let text = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/creator-name/names.json"
        ))
        .unwrap();
        let fixture: serde_json::Value = serde_json::from_str(&text).unwrap();
        let gatekeeper = fixture["gatekeeper"].as_str().unwrap();
        let home = home_of(gatekeeper);
        for case in fixture["cases"].as_array().unwrap() {
            let name = case["name"].as_str().unwrap();
            let id = case["id"].as_str().unwrap().parse::<Uuid>().unwrap();
            let account = case["account"]
                .as_array()
                .map(|pair| UserName::new(pair[0].as_str().unwrap(), pair[1].as_str().unwrap()));
            let grid_user = case["gridUser"].as_str().map(str::to_owned);
            let source = Arc::new(Scripted {
                home: home.clone(),
                account,
                grid_user,
                accounts: AtomicUsize::new(0),
                grids: AtomicUsize::new(0),
            });
            let names = RegionNames::start(source.clone());
            for load in case["loads"].as_array().unwrap() {
                cache_creator(&home, &names, id, load.as_str().unwrap());
            }
            let reply = names.name_for(id).await;
            let expected = case["reply"]
                .as_array()
                .map(|pair| UserName::new(pair[0].as_str().unwrap(), pair[1].as_str().unwrap()));
            assert_eq!(reply, expected, "{name}");
            assert_eq!(
                source.accounts.load(Ordering::SeqCst),
                case["accountCalls"].as_u64().unwrap() as usize,
                "{name} account calls"
            );
            assert_eq!(
                source.grids.load(Ordering::SeqCst),
                case["gridCalls"].as_u64().unwrap() as usize,
                "{name} grid calls"
            );
        }
    }
}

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
//   Source/OpenSim.Services.Friends/FriendsService.cs
//   Source/OpenSim.Services.Interfaces/IFriendsService.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! `IFriendsService` over the three plugins.
//!
//! Every answer the C# service gives is here, including the two that differ by
//! overload: `GetFriends(UUID)` builds each row's principal with `new UUID` and
//! so answers a failure for a row whose stored text is not one, while
//! `GetFriends(string)` skips a row whose principal is not a universal user
//! identifier (TB46, fixed at this pin) and reads the others.
//!
//! A database error, a column that is not a number, and a principal that is not
//! a uuid all leave `FriendsService` for the handler, which catches them and
//! answers Failure, as C# does.

use uuid::Uuid;

use super::model::{FriendInfo, FriendRowError};
use super::store::{FriendsStore, StoreError};
use crate::dotnet::{parse_uuid, universal_user_identifier};

#[derive(Debug, thiserror::Error)]
pub enum ServiceError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Row(#[from] FriendRowError),
    #[error("a stored friends principal is not a uuid")]
    Principal,
}

pub struct FriendsService {
    store: FriendsStore,
}

impl FriendsService {
    pub fn new(store: FriendsStore) -> Self {
        Self { store }
    }

    pub fn store(&self) -> &FriendsStore {
        &self.store
    }

    /// `GetFriends(UUID)`: the store binds the canonical spelling of the id.
    pub async fn get_friends(&self, principal: Uuid) -> Result<Vec<FriendInfo>, ServiceError> {
        let rows = self.store.get_friends(&principal.to_string()).await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            // `new UUID(d.PrincipalID)` comes first, as in C#. The query matched
            // this text against the canonical spelling of the id it was given,
            // so a row that does not parse is a database that changed under the
            // pin; C#'s constructor throws and the handler answers Failure.
            let principal_id = parse_uuid(&row.principal_id).ok_or(ServiceError::Principal)?;
            let my_flags = row.my_flags()?;
            let their_flags = row.their_flags()?;
            out.push(FriendInfo {
                principal_id,
                friend: row.friend,
                my_flags,
                their_flags,
            });
        }
        Ok(out)
    }

    /// `GetFriends(string)`: a row whose principal is junk is skipped before
    /// its flags are read, so a junk row with a broken `Flags` column does not
    /// fail the whole reply.
    pub async fn get_friends_text(&self, principal: &str) -> Result<Vec<FriendInfo>, ServiceError> {
        let rows = self.store.get_friends_text(principal).await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            // TB46's fix skips the row here, before any column is read.
            let Some(principal_id) = universal_user_identifier(&row.principal_id) else {
                continue;
            };
            let my_flags = row.my_flags()?;
            let their_flags = row.their_flags()?;
            out.push(FriendInfo {
                principal_id,
                friend: row.friend,
                my_flags,
                their_flags,
            });
        }
        Ok(out)
    }

    /// `StoreFriend`: the rights word is the only column the service writes.
    pub async fn store_friend(
        &self,
        principal: &str,
        friend: &str,
        flags: i32,
    ) -> Result<bool, ServiceError> {
        Ok(self
            .store
            .store(principal, friend, &flags.to_string())
            .await?)
    }

    /// `Delete(string, string)`.
    pub async fn delete(&self, principal: &str, friend: &str) -> Result<bool, ServiceError> {
        Ok(self.store.delete(principal, friend).await?)
    }

    /// `Delete(UUID, string)`: the canonical spelling, as C#'s plugin binds it.
    pub async fn delete_uuid(&self, principal: Uuid, friend: &str) -> Result<bool, ServiceError> {
        Ok(self.store.delete(&principal.to_string(), friend).await?)
    }
}

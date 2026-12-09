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
//   Source/OpenSim.Services.ExperienceService/ExperienceService.cs
//   Source/OpenSim.Services.ExperienceService/ExperienceServiceBase.cs
//   Source/OpenSim.Services.Interfaces/IExperienceService.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! `ExperienceService`: the store calls, the key-value quota and the strings
//! the key-value calls answer with. The console commands the C# service
//! registers are not ported.

use uuid::Uuid;

use super::model::{ExperienceInfo, ExperiencePermission, dotnet_len};
use super::store::{ExperienceStore, StoreError};

/// `MAX_QUOTA`: 128 MiB per experience, compared with the store's byte size
/// plus the .NET lengths of the new key and value.
pub const MAX_QUOTA: i64 = 1024 * 1024 * 128;

pub struct ExperienceService {
    store: ExperienceStore,
}

impl ExperienceService {
    pub fn new(store: ExperienceStore) -> Self {
        Self { store }
    }

    pub fn store(&self) -> &ExperienceStore {
        &self.store
    }

    pub(crate) fn pool_occupancy(&self) -> (u32, u32) {
        self.store.pool_occupancy()
    }

    pub(crate) fn closer(&self) -> ferroan_db::PoolCloser {
        self.store.closer()
    }

    pub async fn permissions(&self, agent: Uuid) -> Result<Vec<(Uuid, bool)>, StoreError> {
        self.store.permissions(agent).await
    }

    pub async fn update_permission(
        &self,
        agent: Uuid,
        experience: Uuid,
        permission: ExperiencePermission,
    ) -> Result<bool, StoreError> {
        match permission {
            ExperiencePermission::None => self.store.forget_permission(agent, experience).await,
            ExperiencePermission::Allowed => {
                self.store.set_permission(agent, experience, true).await
            }
            ExperiencePermission::Blocked => {
                self.store.set_permission(agent, experience, false).await
            }
        }
    }

    pub async fn infos(&self, ids: &[Uuid]) -> Result<Vec<ExperienceInfo>, StoreError> {
        self.store.infos(ids).await
    }

    pub async fn find(&self, search: &str) -> Result<Vec<ExperienceInfo>, StoreError> {
        self.store.find(search).await
    }

    pub async fn agent_experiences(&self, agent: Uuid) -> Result<Vec<Uuid>, StoreError> {
        self.store.owned_by(agent).await
    }

    pub async fn group_experiences(&self, group: Uuid) -> Result<Vec<Uuid>, StoreError> {
        self.store.of_group(group).await
    }

    pub async fn experiences_for_groups(&self, groups: &[Uuid]) -> Result<Vec<Uuid>, StoreError> {
        self.store.of_groups(groups).await
    }

    /// `UpdateExperienceInfo`: write, then read the one row back.
    pub async fn update_info(
        &self,
        info: &ExperienceInfo,
    ) -> Result<Option<ExperienceInfo>, StoreError> {
        if !self.store.update_info(info).await? {
            return Ok(None);
        }
        let mut found = self.store.infos(&[info.public_id]).await?;
        Ok(if found.len() == 1 { found.pop() } else { None })
    }

    pub async fn value(&self, experience: Uuid, key: &str) -> Result<Option<String>, StoreError> {
        self.store.value(experience, key).await
    }

    /// `CreateKeyValue`: `full`, `success`, `error` or `exists`.
    pub async fn create_value(
        &self,
        experience: Uuid,
        key: &str,
        value: &str,
    ) -> Result<&'static str, StoreError> {
        let current = i64::from(self.store.size(experience).await?);
        if current + dotnet_len(key) + dotnet_len(value) > MAX_QUOTA {
            return Ok("full");
        }
        if self.store.value(experience, key).await?.is_some() {
            return Ok("exists");
        }
        Ok(if self.store.set_value(experience, key, value).await? {
            "success"
        } else {
            "error"
        })
    }

    /// `UpdateKeyValue`: `mismatch`, `full`, `success`, `error` or `missing`.
    pub async fn update_value(
        &self,
        experience: Uuid,
        key: &str,
        value: &str,
        check: bool,
        original: &str,
    ) -> Result<&'static str, StoreError> {
        let Some(stored) = self.store.value(experience, key).await? else {
            return Ok("missing");
        };
        if check && stored != original {
            return Ok("mismatch");
        }
        let current = i64::from(self.store.size(experience).await?);
        if current - dotnet_len(&stored) + dotnet_len(value) > MAX_QUOTA {
            return Ok("full");
        }
        Ok(if self.store.set_value(experience, key, value).await? {
            "success"
        } else {
            "error"
        })
    }

    /// `DeleteKey`: `success`, `failed` or `missing`.
    pub async fn delete_key(
        &self,
        experience: Uuid,
        key: &str,
    ) -> Result<&'static str, StoreError> {
        if self.store.value(experience, key).await?.is_none() {
            return Ok("missing");
        }
        Ok(if self.store.delete_key(experience, key).await? {
            "success"
        } else {
            "failed"
        })
    }

    pub async fn key_count(&self, experience: Uuid) -> Result<i32, StoreError> {
        self.store.key_count(experience).await
    }

    pub async fn keys(
        &self,
        experience: Uuid,
        start: i32,
        count: i32,
    ) -> Result<Vec<String>, StoreError> {
        self.store.keys(experience, start, count).await
    }

    pub async fn size(&self, experience: Uuid) -> Result<i32, StoreError> {
        self.store.size(experience).await
    }
}

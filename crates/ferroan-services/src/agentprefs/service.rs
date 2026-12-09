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
//   Source/OpenSim.Services.UserAccountService/AgentPreferencesService.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! `AgentPreferencesService`. A missing row is `None`. `GetLang` is `en-us`
//! when the row is missing or the language is not public.

use std::collections::BTreeMap;

use uuid::Uuid;

use super::model::{AgentPrefs, DEFAULT_LANGUAGE};
use super::store::{AgentPrefsStore, StoreError};

#[derive(Debug, thiserror::Error)]
pub enum ServiceError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("agent preferences row is not readable")]
    Row,
}

pub struct AgentPreferencesService {
    store: AgentPrefsStore,
}

impl AgentPreferencesService {
    pub fn new(store: AgentPrefsStore) -> Self {
        Self { store }
    }

    pub(crate) fn pool_occupancy(&self) -> (u32, u32) {
        self.store.pool_occupancy()
    }

    pub(crate) fn closer(&self) -> ferroan_db::PoolCloser {
        self.store.closer()
    }

    pub async fn get(&self, principal_id: Uuid) -> Result<Option<AgentPrefs>, ServiceError> {
        let Some(data) = self.store.get_prefs(&principal_id.to_string()).await? else {
            return Ok(None);
        };
        AgentPrefs::from_data(&data)
            .map(Some)
            .ok_or(ServiceError::Row)
    }

    pub async fn stored(
        &self,
        principal_id: Uuid,
    ) -> Result<Option<BTreeMap<String, String>>, ServiceError> {
        Ok(self.store.get_prefs(&principal_id.to_string()).await?)
    }

    pub async fn store(&self, prefs: &AgentPrefs) -> Result<bool, ServiceError> {
        Ok(self.store.store(&prefs.to_stored()).await?)
    }

    pub async fn language(&self, principal_id: Uuid) -> Result<String, ServiceError> {
        Ok(match self.get(principal_id).await? {
            Some(prefs) if prefs.language_is_public => prefs.language,
            _ => DEFAULT_LANGUAGE.to_string(),
        })
    }

    pub async fn delete_principal(&self, principal_id: Uuid) -> Result<bool, ServiceError> {
        Ok(self
            .store
            .delete_principal(&principal_id.to_string())
            .await?)
    }
}

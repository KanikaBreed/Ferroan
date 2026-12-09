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
//   Source/OpenSim.Services.MuteListService/MuteListService.cs
//   Source/OpenSim.Framework/Crc32.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! `IMuteListService` over the three plugins.
//!
//! `MuteListRequest` answers the empty list before it looks at the caller's
//! CRC, then one line per row in the order the store returned them, as
//! `"{type} {id} {name}|{flags}\n"` in UTF-8, and compares its `Crc32.Compute`
//! with the CRC the caller sent. A match answers the single byte `1`, except
//! for a caller that sent `0`, which is answered with the empty list.
//!
//! `Crc32` is the pin's own: seed `0xffffffff`, the reflected polynomial
//! `0xedb88320` and a final complement, which is what `crc32fast` already
//! computes and what `flate2` already brings into this crate's dependency
//! graph. No new crate is added.

use std::sync::Arc;

use uuid::Uuid;

use super::model::{MuteData, MuteRowError};
use super::store::{MuteListStore, StoreError};
use crate::account::Clock;

#[derive(Debug, thiserror::Error)]
pub enum ServiceError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Row(#[from] MuteRowError),
}

pub struct MuteListService {
    store: MuteListStore,
    clock: Arc<dyn Clock>,
}

impl MuteListService {
    pub fn new(store: MuteListStore, clock: Arc<dyn Clock>) -> Self {
        Self { store, clock }
    }

    pub fn store(&self) -> &MuteListStore {
        &self.store
    }

    pub fn clock(&self) -> &Arc<dyn Clock> {
        &self.clock
    }

    /// `MuteListRequest(UUID, uint)`. C# answers `null` when its database is
    /// missing, which this service cannot be; the handler base64-encodes both
    /// `null` and the empty array to the empty string, so the two are one
    /// answer here.
    pub async fn mute_list_request(&self, agent: Uuid, crc: u32) -> Result<Vec<u8>, ServiceError> {
        let rows = self.store.get(agent).await?;
        if rows.is_empty() {
            return Ok(Vec::new());
        }
        let mut text = String::new();
        for row in rows.iter() {
            text.push_str(&format!(
                "{} {} {}|{}\n",
                row.mute_type()?,
                row.mute_id()?,
                row.mute_name(),
                row.mute_flags()?
            ));
        }
        let filedata = text.as_bytes();
        let data_crc = crc32fast::hash(filedata);
        if data_crc == crc {
            if crc == 0 {
                return Ok(Vec::new());
            }
            return Ok(vec![1]);
        }
        Ok(filedata.to_vec())
    }

    /// `UpdateMute`, which stores the row.
    pub async fn update_mute(&self, mute: &MuteData) -> Result<bool, ServiceError> {
        Ok(self.store.store(mute).await?)
    }

    /// `RemoveMute`, which deletes one row of one agent.
    pub async fn remove_mute(
        &self,
        agent: Uuid,
        mute: Uuid,
        name: &str,
    ) -> Result<bool, ServiceError> {
        Ok(self.store.delete(agent, mute, name).await?)
    }

    /// `Util.UnixTimeSinceEpoch()`, the stamp a request without one gets.
    pub fn now(&self) -> i32 {
        self.clock.unix_time()
    }
}

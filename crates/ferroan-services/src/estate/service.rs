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
//   Source/OpenSim.Services.EstateService/EstateDataService.cs
//   Source/OpenSim.Services.Interfaces/IEstateDataService.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! `EstateDataService`: each call goes to the store unchanged.

use uuid::Uuid;

use super::model::EstateSettings;
use super::store::{EstateStore, StoreError};

pub struct EstateDataService {
    store: EstateStore,
}

impl EstateDataService {
    pub fn new(store: EstateStore) -> Self {
        Self { store }
    }

    pub fn store(&self) -> &EstateStore {
        &self.store
    }

    pub(crate) fn pool_occupancy(&self) -> (u32, u32) {
        self.store.pool_occupancy()
    }

    pub(crate) fn closer(&self) -> ferroan_db::PoolCloser {
        self.store.closer()
    }

    pub async fn load_by_region(
        &self,
        region: Uuid,
        create: bool,
    ) -> Result<Option<EstateSettings>, StoreError> {
        self.store.load_by_region(region, create).await
    }

    pub async fn load_by_id(&self, estate_id: i32) -> Result<Option<EstateSettings>, StoreError> {
        self.store.load_by_id(estate_id).await
    }

    pub async fn load_all(&self) -> Result<Vec<EstateSettings>, StoreError> {
        self.store.load_all().await
    }

    pub async fn store_settings(&self, es: &EstateSettings) -> Result<(), StoreError> {
        self.store.store(es).await
    }

    pub async fn estates_named(&self, name: &str) -> Result<Vec<i32>, StoreError> {
        self.store.by_name(name).await
    }

    pub async fn estates_owned_by(&self, owner: Uuid) -> Result<Vec<i32>, StoreError> {
        self.store.by_owner(owner).await
    }

    pub async fn link_region(&self, region: Uuid, estate_id: i32) -> Result<bool, StoreError> {
        self.store.link_region(region, estate_id).await
    }

    pub async fn regions(&self, estate_id: i32) -> Result<Vec<Uuid>, StoreError> {
        self.store.regions(estate_id).await
    }
}

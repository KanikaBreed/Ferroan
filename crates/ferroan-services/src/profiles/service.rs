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
//   Source/OpenSim.Services.UserProfilesService/UserProfilesService.cs (66-254,
//     with the `SetUserAppData` stub at 251-254)
//   Source/OpenSim.Services.UserProfilesService/UserProfilesServiceBase.cs
//     (50-84, whose storage-plugin load is the pool and store
//     `crate::profiles::http` opens from configuration; the store has no realm,
//     so the `Realm` the base reads at 77 is read and not passed, as Q34a
//     recorded)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! `IUserProfilesService`: the eighteen operations the handlers run, over the
//! [`ProfilesStore`](super::store::ProfilesStore) of Q34a to Q34c.
//!
//! Each method follows its C# counterpart at the lines its comments name, the
//! `result` out-parameter included: the store writes it on the two reads whose
//! plugin catch copies the driver's message into it (the preference read and
//! the app-data miss), the service writes it on the success and account-failure
//! paths, and a store failure Ferroan reports as [`StoreError`] instead of the
//! pin's driver text reaches the handler's catch as the C# exception does.
//!
//! The account lookup is the one dependency the service carries: C# loads the
//! plugin `[UserProfilesService] UserAccountService` names and type-checks it
//! at every empty-email lookup (162, 199), so a name for any other plugin, a
//! missing name and a lookup that throws all answer the one result string
//! [`ACCOUNT_SETTINGS_ERROR`]. [`crate::profiles::http`] opens the pin's
//! `UserAccountService` over the `[UserAccountService]` section when the name
//! is that plugin's, and leaves the lookup answering the error here when it is
//! not; the null account whose `.Email` throws (GetUserAccount answers null for
//! a row that is not there) is the `Ok(None)` arm below.

use std::sync::Arc;

use uuid::Uuid;

use crate::account::AccountService;

use super::model::{
    ClassifiedRecord, PickRecord, UserAppData, UserClassifiedAdd, UserPreferences,
    UserProfileNotes, UserProfilePick, UserProfileProperties,
};
use super::store::{ProfilesStore, StoreError};
use super::wire::Osd;

/// `UserProfilesService.cs` 177, 184, 217 and 224: the one result string the
/// account lookup's failure paths carry — the plugin that is not the pin's
/// `UserAccountService`, the exception its `GetUserAccount` throws, and the
/// null account whose `.Email` throws.
pub const ACCOUNT_SETTINGS_ERROR: &str = "UserAccountService settings error in UserProfileService!";

/// The eighteen service operations, over the store and the account service the
/// connector loaded (`UserProfilesService.cs` 40-63).
pub struct ProfilesService {
    store: Arc<ProfilesStore>,
    /// `[UserProfilesService] UserAccountService` when it names the pin's
    /// `UserAccountService` and that service opened; `None` otherwise, which is
    /// the C# null the type check at 162 and 199 refuses.
    accounts: Option<Arc<AccountService>>,
}

impl ProfilesService {
    pub fn new(store: ProfilesStore, accounts: Option<AccountService>) -> Self {
        Self {
            store: Arc::new(store),
            accounts: accounts.map(Arc::new),
        }
    }

    /// The store, for the service replay's clock pin and the pool close.
    pub const fn store(&self) -> &Arc<ProfilesStore> {
        &self.store
    }

    // --------------------------------------------------------------- reads

    /// `AvatarClassifiedsRequest` (66-70): the store's records as the array the
    /// pin's `GetClassifiedRecords` builds — one map per row, the UUID member
    /// an `Osd::Uuid` the writer drops at the zero UUID and the name a string
    /// (`SQLiteUserProfilesData.cs` 100-116).
    pub async fn avatar_classifieds_request(&self, creator_id: Uuid) -> Result<Osd, StoreError> {
        let records = self.store.get_classified_records(creator_id).await?;
        Ok(Osd::Array(
            records
                .iter()
                .map(|record: &ClassifiedRecord| {
                    let mut row = Osd::map();
                    row.insert("classifieduuid", Osd::Uuid(record.classified_uuid));
                    row.insert("name", Osd::String(record.name.clone()));
                    row
                })
                .collect(),
        ))
    }

    /// `AvatarPicksRequest` (100-104): one map per row, both members strings —
    /// `GetAvatarPicks` reads `pickuuid` through a hard `(string)` cast
    /// (`SQLiteUserProfilesData.cs` 311-312), so the zero UUID stays its text
    /// and the writer keeps it, as the capture's "avatarpicksrequest after
    /// delete" step records.
    pub async fn avatar_picks_request(&self, creator_id: Uuid) -> Result<Osd, StoreError> {
        let records = self.store.get_avatar_picks(creator_id).await?;
        Ok(Osd::Array(
            records
                .iter()
                .map(|record: &PickRecord| {
                    let mut row = Osd::map();
                    row.insert("pickuuid", Osd::String(record.pick_uuid.clone()));
                    row.insert("name", Osd::String(record.name.clone()));
                    row
                })
                .collect(),
        ))
    }

    /// `AvatarImageAssetsRequest` (238-242): the store's snapshots as strings,
    /// which is what the pin's `GetUserImageAssets` adds (`SQLiteUserProfilesData.cs`
    /// 927, 941, 957-958).
    pub async fn avatar_image_assets_request(&self, avatar_id: Uuid) -> Result<Osd, StoreError> {
        let images = self.store.get_user_image_assets(avatar_id).await?;
        Ok(Osd::Array(
            images
                .iter()
                .map(|image| Osd::String(image.clone()))
                .collect(),
        ))
    }

    // ------------------------------------------------------------- writes

    /// `ClassifiedUpdate` (72-80): the store stamps the clock into the model
    /// and writes the row; `result` carries the pin's `"success"` and nothing
    /// else, because the Rust store reports a driver failure as [`StoreError`]
    /// instead of copying the driver's message into it.
    pub async fn classified_update(
        &self,
        ad: &mut UserClassifiedAdd,
        result: &mut String,
    ) -> Result<bool, StoreError> {
        if !self.store.update_classified_record(ad).await? {
            return Ok(false);
        }
        *result = "success".to_string();
        Ok(true)
    }

    /// `ClassifiedDelete` (82-88). On SQLite the pin's delete never binds and
    /// the row survives (TB312); the store answers the same false.
    pub async fn classified_delete(&self, record_id: Uuid) -> Result<bool, StoreError> {
        self.store.delete_classified_record(record_id).await
    }

    /// `ClassifiedInfoRequest` (90-96): the store fills the model; a miss
    /// leaves the caller's instance standing and still answers true. The pin
    /// writes `result` only on the `ExecuteReader` failure, which the store
    /// reports as [`StoreError`].
    pub async fn classified_info_request(
        &self,
        ad: &mut UserClassifiedAdd,
        _result: &mut String,
    ) -> Result<bool, StoreError> {
        self.store.get_classified_info(ad).await
    }

    /// `PickInfoRequest` (106-111): the answer is always true, the model is
    /// replaced by what the store reads — a miss reads the fresh instance — and
    /// `result` is `"OK"`.
    pub async fn pick_info_request(
        &self,
        pick: &mut UserProfilePick,
        result: &mut String,
    ) -> Result<bool, StoreError> {
        *pick = self
            .store
            .get_pick_info(pick.creator_id, pick.pick_id)
            .await?;
        *result = "OK".to_string();
        Ok(true)
    }

    /// `PicksUpdate` (113-116): the store's answer, passed through. The pin's
    /// `UpdatePicksRecord` takes no `result`.
    pub async fn picks_update(&self, pick: &UserProfilePick) -> Result<bool, StoreError> {
        self.store.update_picks_record(pick).await
    }

    /// `PicksDelete` (118-121).
    pub async fn picks_delete(&self, pick_id: Uuid) -> Result<bool, StoreError> {
        self.store.delete_picks_record(pick_id).await
    }

    /// `AvatarNotesRequest` (125-128): always true on SQLite; a miss leaves the
    /// caller's `notes` — null on a fresh instance — standing.
    pub async fn avatar_notes_request(
        &self,
        note: &mut UserProfileNotes,
    ) -> Result<bool, StoreError> {
        self.store.get_avatar_notes(note).await
    }

    /// `NotesUpdate` (130-133): the store's answer. The pin passes `result` to
    /// the plugin, whose catch copies the driver's message into it; the Rust
    /// store swallows a driver failure into its false, and the handler's two
    /// true answers (UserProfilesHandlers.cs 334-339) never read `result`.
    pub async fn notes_update(
        &self,
        note: &mut UserProfileNotes,
        _result: &mut String,
    ) -> Result<bool, StoreError> {
        self.store.update_avatar_notes(note).await
    }

    /// `AvatarPropertiesRequest` (137-140): the store's answer. On a hit it
    /// fills ten fields and leaves the two publish flags alone; on a miss it
    /// resets all thirteen and inserts the row.
    pub async fn avatar_properties_request(
        &self,
        prop: &mut UserProfileProperties,
        _result: &mut String,
    ) -> Result<bool, StoreError> {
        self.store.get_avatar_properties(prop).await
    }

    /// `AvatarPropertiesUpdate` (142-145): an UPDATE that matches no row when
    /// the profile does not exist yet, and the pin answers true over a write
    /// that never landed.
    pub async fn avatar_properties_update(
        &self,
        prop: &UserProfileProperties,
        _result: &mut String,
    ) -> Result<bool, StoreError> {
        self.store.update_avatar_properties(prop).await
    }

    /// `AvatarInterestsUpdate` (149-152).
    pub async fn avatar_interests_update(
        &self,
        prop: &UserProfileProperties,
        _result: &mut String,
    ) -> Result<bool, StoreError> {
        self.store.update_avatar_interests(prop).await
    }

    /// `UserPreferencesUpdate` (157-189): an empty email is looked up in the
    /// account service and copied from the account, and every failure of that
    /// lookup — no account service, a lookup that throws, an account that is
    /// not there — answers [`ACCOUNT_SETTINGS_ERROR`] and false. The store's
    /// UPDATE then runs; on SQLite it never stores a row (TB317's note in the
    /// store), and the pin answers true over it the same way.
    pub async fn user_preferences_update(
        &self,
        pref: &mut UserPreferences,
        result: &mut String,
    ) -> Result<bool, StoreError> {
        if pref.email.is_empty() {
            // 159-187: no account service is the type check's false, a lookup
            // that throws is the catch at 174-179, and a missing row is the
            // null account whose `.Email` throws at 167 — all three answer the
            // one string and false, and the update never runs.
            let Some(accounts) = &self.accounts else {
                *result = ACCOUNT_SETTINGS_ERROR.to_string();
                return Ok(false);
            };
            match accounts.get_by_principal(Uuid::nil(), pref.user_id).await {
                Ok(Some(account)) => {
                    if account.email.is_empty() {
                        pref.email = String::new();
                    } else {
                        pref.email = account.email.clone();
                    }
                }
                Ok(None) | Err(_) => {
                    *result = ACCOUNT_SETTINGS_ERROR.to_string();
                    return Ok(false);
                }
            }
        }
        self.store.update_user_preferences(pref).await
    }

    /// `UserPreferencesRequest` (191-233): the store's read first — on SQLite
    /// it always answers false with the pinned message (TB313), which is what
    /// the capture's two preference steps record — and then the same account
    /// lookup, whose success writes the email back through the update (211,
    /// its answer dropped as C# drops it and its failure propagated as C#
    /// propagates the exception). An email still empty at the end becomes
    /// `"No Email Address On Record"` (229-230).
    pub async fn user_preferences_request(
        &self,
        pref: &mut UserPreferences,
        result: &mut String,
    ) -> Result<bool, StoreError> {
        if !self.store.get_user_preferences(pref, result).await? {
            return Ok(false);
        }
        if pref.email.is_empty() {
            let Some(accounts) = &self.accounts else {
                *result = ACCOUNT_SETTINGS_ERROR.to_string();
                return Ok(false);
            };
            match accounts.get_by_principal(Uuid::nil(), pref.user_id).await {
                Ok(Some(account)) => {
                    if account.email.is_empty() {
                        pref.email = String::new();
                    } else {
                        pref.email = account.email.clone();
                        // 211: the write-back. Its answer is dropped, as C#
                        // drops it; a failure is not — the `?` lets it reach the
                        // handler's catch as the C# exception does.
                        let _dropped = self.store.update_user_preferences(pref).await?;
                    }
                }
                // `Ok(None)` is the null account whose `.Email` throws at 204,
                // and `Err` is the throw the catch at 214-219 names; both answer
                // the one string and false, as 218 and 225 do.
                Ok(None) | Err(_) => {
                    *result = ACCOUNT_SETTINGS_ERROR.to_string();
                    return Ok(false);
                }
            }
        }
        if pref.email.is_empty() {
            pref.email = "No Email Address On Record".to_string();
        }
        Ok(true)
    }

    // ------------------------------------------------------------ app data

    /// `RequestUserAppData` (246-249): the store's read, which on SQLite
    /// answers false with the pinned `NullReferenceException` message for a key
    /// the table does not hold (TB314).
    pub async fn request_user_app_data(
        &self,
        prop: &mut UserAppData,
        result: &mut String,
    ) -> Result<bool, StoreError> {
        self.store.get_user_app_data(prop, result).await
    }

    /// `SetUserAppData` (251-254): the stub. It answers true and writes
    /// nothing, so the handler echoes the deserialized model back; the store's
    /// `SetUserAppData` — which Q34a ports because the interface declares it
    /// and the cross-read covers all eighteen operations — is deliberately not
    /// called, and the handler's success reply is the capture's "user_data_update"
    /// step beside the two "user_data_request" steps that still miss.
    pub fn set_user_app_data(&self, _prop: &UserAppData, _result: &mut String) -> bool {
        true
    }
}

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
//   Source/OpenSim.Framework/UserProfiles.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! The six model classes `IProfilesData` carries, and the three row shapes the
//! store reads back.
//!
//! Field order, names and defaults are those of `UserProfiles.cs` 33-124: the
//! six classes declare public fields and no properties, and the fields with an
//! initializer keep it (`GlobalPos` is `"<0,0,0>"`, `Name` and the rest of the
//! text are empty, the numbers are zero and the UUIDs are the zero UUID).
//! `UserProfileNotes.Notes` has no initializer, so a fresh instance carries
//! `None` here and C#'s `null`, which `UpdateAvatarNotes` reads as empty.
//!
//! `UserAppData` holds its `UserId` and `TagId` as text, not as UUIDs, exactly
//! as the C# class does; the store binds them with `ToString`, which on a
//! `string` is the text itself.

use uuid::Uuid;

/// `UserClassifiedAdd` (`UserProfiles.cs` 33-49).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UserClassifiedAdd {
    pub classified_id: Uuid,
    pub creator_id: Uuid,
    pub creation_date: i32,
    pub expiration_date: i32,
    pub category: i32,
    pub name: String,
    pub description: String,
    pub parcel_id: Uuid,
    pub parent_estate: i32,
    pub snapshot_id: Uuid,
    pub sim_name: String,
    pub global_pos: String,
    pub parcel_name: String,
    pub flags: u8,
    pub price: i32,
}

impl UserClassifiedAdd {
    /// The C# field initializers: every text field empty except `GlobalPos`.
    pub fn new() -> Self {
        Self {
            global_pos: "<0,0,0>".to_string(),
            ..Self::default()
        }
    }
}

/// `UserProfileProperties` (`UserProfiles.cs` 51-66).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UserProfileProperties {
    pub user_id: Uuid,
    pub partner_id: Uuid,
    pub publish_profile: bool,
    pub publish_mature: bool,
    pub web_url: String,
    pub want_to_mask: i32,
    pub want_to_text: String,
    pub skills_mask: i32,
    pub skills_text: String,
    pub language: String,
    pub image_id: Uuid,
    pub about_text: String,
    pub first_life_image_id: Uuid,
    pub first_life_text: String,
}

impl UserProfileProperties {
    pub fn new() -> Self {
        Self::default()
    }
}

/// `UserProfilePick` (`UserProfiles.cs` 68-83).
///
/// `Gatekeeper` has no column in any of the three SQLite migrations, so on this
/// backend it is never written and never read back; it stays here because the
/// class carries it and the other two stores do read it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UserProfilePick {
    pub pick_id: Uuid,
    pub creator_id: Uuid,
    pub top_pick: bool,
    pub name: String,
    pub original_name: String,
    pub desc: String,
    pub parcel_id: Uuid,
    pub snapshot_id: Uuid,
    pub parcel_name: String,
    pub sim_name: String,
    pub global_pos: String,
    pub gatekeeper: String,
    pub sort_order: i32,
    pub enabled: bool,
}

impl UserProfilePick {
    pub fn new() -> Self {
        Self {
            global_pos: "<0,0,0>".to_string(),
            ..Self::default()
        }
    }
}

/// `UserProfileNotes` (`UserProfiles.cs` 85-90). `notes` is C#'s `null` until
/// something reads or writes it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UserProfileNotes {
    pub user_id: Uuid,
    pub target_id: Uuid,
    pub notes: Option<String>,
}

impl UserProfileNotes {
    pub fn new(user_id: Uuid, target_id: Uuid) -> Self {
        Self {
            user_id,
            target_id,
            notes: None,
        }
    }
}

/// `UserPreferences` (`UserProfiles.cs` 92-98).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UserPreferences {
    pub user_id: Uuid,
    pub im_via_email: bool,
    pub visible: bool,
    pub email: String,
}

impl UserPreferences {
    pub fn new() -> Self {
        Self::default()
    }
}

/// `UserAppData` (`UserProfiles.cs` 116-122). Both keys are text.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UserAppData {
    pub tag_id: String,
    pub data_key: String,
    pub user_id: String,
    pub data_val: String,
}

impl UserAppData {
    pub fn new() -> Self {
        Self {
            user_id: Uuid::nil().to_string(),
            ..Self::default()
        }
    }
}

/// One `classifieds` row as `GetClassifiedRecords` reads it (85-121): the two
/// columns the SELECT names. `UUID.TryParse` leaves the zero UUID when the
/// stored text is not a UUID, and `Convert.ToString` turns a SQL NULL into the
/// empty string, so neither field can be absent.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ClassifiedRecord {
    pub classified_uuid: Uuid,
    pub name: String,
}

/// One `userpicks` row as `GetAvatarPicks` reads it (289-324): the two columns
/// the SELECT names, both through a hard `(string)` cast, so a row whose text
/// is not text ends the read where it stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickRecord {
    pub pick_uuid: String,
    pub name: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The C# defaults are what a fresh instance carries, and they are what the
    /// serializer's dropping of defaults is measured against.
    #[test]
    fn defaults_match_the_csharp_field_initializers() {
        let ad = UserClassifiedAdd::new();
        assert_eq!(ad.global_pos, "<0,0,0>");
        assert_eq!(ad.name, "");
        assert_eq!(ad.description, "");
        assert_eq!(ad.parcel_name, "");
        assert_eq!(ad.sim_name, "");
        assert_eq!(ad.parent_estate, 0);
        assert_eq!(ad.flags, 0);
        assert_eq!(ad.price, 0);
        assert_eq!(ad.creation_date, 0);
        assert_eq!(ad.expiration_date, 0);
        assert_eq!(ad.classified_id, Uuid::nil());
        assert_eq!(ad.creator_id, Uuid::nil());

        let pick = UserProfilePick::new();
        assert_eq!(pick.global_pos, "<0,0,0>");
        assert!(!pick.top_pick);
        assert!(!pick.enabled);
        assert_eq!(pick.sort_order, 0);
        assert_eq!(pick.gatekeeper, "");

        // `Notes` has no initializer in C#, so it is null and not "".
        let notes = UserProfileNotes::new(Uuid::nil(), Uuid::nil());
        assert_eq!(notes.notes, None);
        assert!(notes.notes.as_deref().unwrap_or("").is_empty());

        let app = UserAppData::new();
        assert_eq!(app.user_id, "00000000-0000-0000-0000-000000000000");
        assert_eq!(app.tag_id, "");
        assert_eq!(app.data_key, "");
        assert_eq!(app.data_val, "");

        let props = UserProfileProperties::new();
        assert_eq!(props.web_url, "");
        assert_eq!(props.want_to_mask, 0);
        assert!(!props.publish_profile);
        assert!(!props.publish_mature);
    }

    /// A zero UUID has one spelling on both sides, and the store binds it as
    /// that text.
    #[test]
    fn the_zero_uuid_has_one_text_form() {
        assert_eq!(
            Uuid::nil().to_string(),
            "00000000-0000-0000-0000-000000000000"
        );
        let parsed: Uuid = "00000000-0000-0000-0000-000000000000".parse().unwrap();
        assert_eq!(parsed, Uuid::nil());
    }
}

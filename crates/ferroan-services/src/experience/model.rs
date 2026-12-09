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
//   Source/OpenSim.Services.Interfaces/IExperienceService.cs
//   Source/OpenSim.Framework/ExperienceData.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! `ExperienceInfo`: its `ToDictionary` order and its dictionary constructor.
//! `ExperienceInfoData` holds the same ten fields; the service copies one into
//! the other unchanged, so one type serves both.

use ferroan_http::{Field, FieldMap};
use uuid::Uuid;

use crate::agentprefs::model::parse_uuid;
use crate::estate::model::parse_dotnet_i32;

/// `object.ToString()` on a `[]` form value.
pub(crate) const LIST_TEXT: &str = "System.Collections.Generic.List`1[System.String]";

/// `ExperiencePermission`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExperiencePermission {
    None,
    Allowed,
    Blocked,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExperienceInfo {
    pub public_id: Uuid,
    pub owner_id: Uuid,
    pub group_id: Uuid,
    pub name: String,
    pub description: String,
    pub logo: Uuid,
    pub marketplace: String,
    pub slurl: String,
    pub properties: i32,
    pub maturity: i32,
}

/// A form value the constructor throws on.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("experience form field {0} does not parse")]
pub struct FormError(pub &'static str);

impl ExperienceInfo {
    /// `ToDictionary`: `properties` before `maturity`.
    pub fn to_map(&self) -> FieldMap {
        let mut map = FieldMap::new();
        map.insert("public_id".into(), Field::Uuid(self.public_id.to_string()));
        map.insert("owner_id".into(), Field::Uuid(self.owner_id.to_string()));
        map.insert("group_id".into(), Field::Uuid(self.group_id.to_string()));
        map.insert("name".into(), Field::Str(self.name.clone()));
        map.insert("description".into(), Field::Str(self.description.clone()));
        map.insert("logo".into(), Field::Uuid(self.logo.to_string()));
        map.insert("marketplace".into(), Field::Str(self.marketplace.clone()));
        map.insert("slurl".into(), Field::Str(self.slurl.clone()));
        map.insert("properties".into(), Field::Int(self.properties));
        map.insert("maturity".into(), Field::Int(self.maturity));
        map
    }

    /// `ExperienceInfo(Dictionary<string, object>)`: a missing key keeps the
    /// default; a present one is `ToString()` and `UUID.Parse` or `int.Parse`.
    pub fn from_form(form: &FieldMap) -> Result<Self, FormError> {
        let mut info = Self::default();
        let id = |key: &'static str| -> Result<Option<Uuid>, FormError> {
            form.get(key)
                .map(|value| parse_uuid(&form_text(value)).ok_or(FormError(key)))
                .transpose()
        };
        let number = |key: &'static str| -> Result<Option<i32>, FormError> {
            form.get(key)
                .map(|value| parse_dotnet_i32(&form_text(value)).ok_or(FormError(key)))
                .transpose()
        };
        let text = |key: &str| form.get(key).map(form_text);
        if let Some(value) = id("public_id")? {
            info.public_id = value;
        }
        if let Some(value) = id("owner_id")? {
            info.owner_id = value;
        }
        if let Some(value) = id("group_id")? {
            info.group_id = value;
        }
        if let Some(value) = text("name") {
            info.name = value;
        }
        if let Some(value) = text("description") {
            info.description = value;
        }
        if let Some(value) = id("logo")? {
            info.logo = value;
        }
        if let Some(value) = text("marketplace") {
            info.marketplace = value;
        }
        if let Some(value) = text("slurl") {
            info.slurl = value;
        }
        if let Some(value) = number("properties")? {
            info.properties = value;
        }
        if let Some(value) = number("maturity")? {
            info.maturity = value;
        }
        Ok(info)
    }
}

/// `object.ToString()` on a parsed form value.
pub(crate) fn form_text(value: &Field) -> String {
    match value {
        Field::Str(text) | Field::Uuid(text) => text.clone(),
        Field::List(_) => LIST_TEXT.to_string(),
        Field::Bool(true) => "True".to_string(),
        Field::Bool(false) => "False".to_string(),
        Field::Int(number) => number.to_string(),
        Field::Map(_) => {
            "System.Collections.Generic.Dictionary`2[System.String,System.Object]".to_string()
        }
        Field::Null => String::new(),
    }
}

/// The length .NET reports for a string: UTF-16 code units.
pub(crate) fn dotnet_len(text: &str) -> i64 {
    text.encode_utf16().count() as i64
}

#[cfg(test)]
mod tests {
    use ferroan_http::{Field, FieldMap};

    use super::{ExperienceInfo, FormError, LIST_TEXT};

    #[test]
    fn missing_keys_keep_defaults_and_lists_do_not_parse() {
        let mut form = FieldMap::new();
        form.insert(
            "public_id".into(),
            Field::Str("66666666-6666-4666-8666-666666666666".into()),
        );
        form.insert("name".into(), Field::List(vec!["x".into()]));
        let info = ExperienceInfo::from_form(&form).unwrap();
        assert_eq!(info.name, LIST_TEXT);
        assert_eq!(info.maturity, 0);
        form.insert("maturity".into(), Field::Str("high".into()));
        assert_eq!(ExperienceInfo::from_form(&form), Err(FormError("maturity")));
        form.insert("maturity".into(), Field::Str(" +13 ".into()));
        assert_eq!(ExperienceInfo::from_form(&form).unwrap().maturity, 13);
        let keys: Vec<_> = ExperienceInfo::default().to_map().into_keys().collect();
        assert_eq!(keys[8], "properties");
        assert_eq!(keys[9], "maturity");
    }
}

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
//   Source/OpenSim.Services.Interfaces/IAgentPreferencesService.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! `AgentPrefs` fields and the dictionary constructor.

use std::collections::BTreeMap;

use uuid::Uuid;

pub const DEFAULT_REALM: &str = "AgentPrefs";
pub const DEFAULT_LANGUAGE: &str = "en-us";

const KEYS: [&str; 8] = [
    "PrincipalID",
    "AccessPrefs",
    "HoverHeight",
    "Language",
    "LanguageIsPublic",
    "PermEveryone",
    "PermGroup",
    "PermNextOwner",
];

#[derive(Clone, Debug, PartialEq)]
pub struct AgentPrefs {
    pub principal_id: Uuid,
    pub access_prefs: String,
    pub hover_height: f32,
    pub language: String,
    pub language_is_public: bool,
    pub perm_everyone: i32,
    pub perm_group: i32,
    pub perm_next_owner: i32,
}

impl AgentPrefs {
    pub fn new(principal_id: Uuid) -> Self {
        Self {
            principal_id,
            access_prefs: "M".to_string(),
            hover_height: 0.0,
            language: DEFAULT_LANGUAGE.to_string(),
            language_is_public: true,
            perm_everyone: 0,
            perm_group: 0,
            perm_next_owner: 0,
        }
    }

    /// `AgentPrefs(Dictionary<string, string>)`. A present value that does not
    /// parse is the constructor's exception.
    pub fn from_data(data: &BTreeMap<String, String>) -> Option<Self> {
        let mut prefs = Self::new(Uuid::nil());
        if let Some(text) = data.get("PrincipalID") {
            prefs.principal_id = parse_uuid(text).unwrap_or(Uuid::nil());
        }
        if let Some(text) = data.get("AccessPrefs") {
            prefs.access_prefs.clone_from(text);
        }
        if let Some(text) = data.get("HoverHeight") {
            prefs.hover_height = parse_f32(text)?;
        }
        if let Some(text) = data.get("Language") {
            prefs.language.clone_from(text);
        }
        if let Some(text) = data.get("LanguageIsPublic") {
            prefs.language_is_public = language_public(text)?;
        }
        if let Some(text) = data.get("PermEveryone") {
            prefs.perm_everyone = parse_i32(text)?;
        }
        if let Some(text) = data.get("PermGroup") {
            prefs.perm_group = parse_i32(text)?;
        }
        if let Some(text) = data.get("PermNextOwner") {
            prefs.perm_next_owner = parse_i32(text)?;
        }
        Some(prefs)
    }

    /// The seven strings `StoreAgentPreferences` writes. `LanguageIsPublic` is
    /// `"1"` or `"0"`, not the XML `True`/`False` spelling.
    pub fn to_stored(&self) -> BTreeMap<String, String> {
        BTreeMap::from([
            ("PrincipalID".to_string(), self.principal_id.to_string()),
            ("AccessPrefs".to_string(), self.access_prefs.clone()),
            ("HoverHeight".to_string(), float_text(self.hover_height)),
            ("Language".to_string(), self.language.clone()),
            (
                "LanguageIsPublic".to_string(),
                if self.language_is_public { "1" } else { "0" }.to_string(),
            ),
            ("PermEveryone".to_string(), self.perm_everyone.to_string()),
            ("PermGroup".to_string(), self.perm_group.to_string()),
            (
                "PermNextOwner".to_string(),
                self.perm_next_owner.to_string(),
            ),
        ])
    }

    /// `ToKeyValuePairs`, in the dictionary's insertion order.
    pub fn to_pairs(&self) -> Vec<(String, String)> {
        vec![
            ("PrincipalID".to_string(), self.principal_id.to_string()),
            ("AccessPrefs".to_string(), self.access_prefs.clone()),
            ("HoverHeight".to_string(), float_text(self.hover_height)),
            ("Language".to_string(), self.language.clone()),
            (
                "LanguageIsPublic".to_string(),
                if self.language_is_public {
                    "True"
                } else {
                    "False"
                }
                .to_string(),
            ),
            ("PermEveryone".to_string(), self.perm_everyone.to_string()),
            ("PermGroup".to_string(), self.perm_group.to_string()),
            (
                "PermNextOwner".to_string(),
                self.perm_next_owner.to_string(),
            ),
        ]
    }
}

pub fn stored_keys() -> &'static [&'static str] {
    &KEYS
}

pub fn parse_uuid(raw: &str) -> Option<Uuid> {
    let trimmed = raw.trim();
    let text = trimmed
        .strip_prefix('{')
        .and_then(|rest| rest.strip_suffix('}'))
        .unwrap_or(trimmed);
    let text = text.trim_matches(' ');
    if !matches!(text.len(), 32 | 36) {
        return None;
    }
    Uuid::parse_str(text).ok()
}

pub fn parse_f32(raw: &str) -> Option<f32> {
    let text = raw.trim();
    match text.to_ascii_lowercase().as_str() {
        "infinity" | "+infinity" => return Some(f32::INFINITY),
        "-infinity" => return Some(f32::NEG_INFINITY),
        "nan" => return Some(f32::NAN),
        "inf" | "+inf" | "-inf" => return None,
        _ => {}
    }
    text.parse().ok()
}

pub fn parse_i32(raw: &str) -> Option<i32> {
    raw.trim().parse().ok()
}

pub fn parse_bool(raw: &str) -> Option<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

/// `float.ToString()` and `double.ToString()` for the values this service stores.
pub fn float_text(value: f32) -> String {
    let text = format!("{value}");
    if text == "-0" { "0".to_string() } else { text }
}

pub fn double_text(value: f64) -> String {
    let text = format!("{value}");
    if text == "-0" { "0".to_string() } else { text }
}

fn language_public(text: &str) -> Option<bool> {
    if text == "1" {
        return Some(true);
    }
    let ch = text.chars().next()?;
    Some(ch == 't' || ch == 'T')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dictionary_constructor_matches_the_pin() {
        let mut data = BTreeMap::from([
            ("AccessPrefs".to_string(), "A".to_string()),
            ("HoverHeight".to_string(), "1.25".to_string()),
            ("Language".to_string(), "fr".to_string()),
            ("LanguageIsPublic".to_string(), "True".to_string()),
            ("PermEveryone".to_string(), "7".to_string()),
        ]);
        let prefs = AgentPrefs::from_data(&data).expect("row");
        assert!(prefs.language_is_public);
        assert_eq!(prefs.hover_height, 1.25);
        assert_eq!(prefs.perm_next_owner, 0);
        data.insert("LanguageIsPublic".to_string(), "1".to_string());
        assert!(
            AgentPrefs::from_data(&data)
                .expect("one")
                .language_is_public
        );
        data.insert("LanguageIsPublic".to_string(), "False".to_string());
        assert!(
            !AgentPrefs::from_data(&data)
                .expect("false")
                .language_is_public
        );
        data.insert("LanguageIsPublic".to_string(), String::new());
        assert!(AgentPrefs::from_data(&data).is_none());
        data.insert("HoverHeight".to_string(), "nope".to_string());
        data.insert("LanguageIsPublic".to_string(), "True".to_string());
        assert!(AgentPrefs::from_data(&data).is_none());
    }

    #[test]
    fn bool_parse_rejects_a_digit() {
        assert_eq!(parse_bool("True"), Some(true));
        assert_eq!(parse_bool(" false "), Some(false));
        assert_eq!(parse_bool("1"), None);
        assert_eq!(parse_i32(" 7 "), Some(7));
        assert_eq!(parse_f32("1.25"), Some(1.25));
        assert_eq!(parse_f32("inf"), None);
    }
}

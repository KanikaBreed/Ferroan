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
//   Source/OpenSim.Framework/EstateSettings.cs
//   Source/OpenSim.Framework/EstateBan.cs
//   Source/OpenSim.Framework/Constants.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! `EstateSettings` as the Robust estate routes see it: `ToMap`, the
//! `EstateSettings(Dictionary)` constructor, and the `AddBan` filter the
//! stores apply while loading bans.
//!
//! `ToMap` walks the public properties in declaration order. The six id lists
//! are written only when they are not empty, joined with commas. Bans come
//! last as a nested map. The constructor sets only `string`, `uint`, `bool`
//! and `UUID` properties and the id lists, so `BillableFactor`,
//! `PricePerMeter`, `RedirectGridX`, `RedirectGridY` and `SunPosition` keep
//! their defaults (TB259). The `UseGlobalTime`, `FixedSun` and `SunPosition`
//! setters store false and zero; a value read from a store is kept.

use ferroan_http::{Field, FieldMap};
use uuid::Uuid;

use crate::agentprefs::model::{double_text, float_text, parse_uuid};

/// `Constants.EstateAccessLimits.EstateBans`, the `AddBan` cap on load.
pub const MAX_ESTATE_BANS: usize = 500;

/// `estate.list-rows`: ids in one list, bans in one form, rows in one read.
/// The pin has no cap. A longer list is refused, not truncated.
pub const LIST_ROWS: usize = 4096;

pub(crate) fn list_limit(observed: usize, context: &'static str) {
    ferroan_diag::refuse(
        ferroan_diag::ESTATE_LIST_ROWS,
        ferroan_diag::Kind::Hard,
        LIST_ROWS as u64,
        observed as u64,
        context,
    );
}

/// `EstateBan.ToMap` order, which is also the LitJson property set.
const BAN_KEYS: [&str; 7] = [
    "EstateID",
    "BannedUserID",
    "BanningUserID",
    "BanTime",
    "BannedHostAddress",
    "BannedHostIPMask",
    "BannedHostNameMask",
];

#[derive(Clone, Debug, PartialEq)]
pub struct EstateBan {
    /// Never stored. A loaded ban keeps the default 1.
    pub estate_id: u32,
    pub banned_user: Uuid,
    pub banning_user: Uuid,
    pub ban_time: i32,
    pub host_address: String,
    pub host_mask: String,
    pub name_mask: String,
}

impl EstateBan {
    /// A row from `estateban`: the host fields are `0.0.0.0` and the name
    /// mask is empty, whatever the row holds.
    pub fn loaded(banned_user: Uuid, banning_user: Uuid, ban_time: i32) -> Self {
        Self {
            estate_id: 1,
            banned_user,
            banning_user,
            ban_time,
            host_address: "0.0.0.0".to_string(),
            host_mask: "0.0.0.0".to_string(),
            name_mask: String::new(),
        }
    }

    fn blank() -> Self {
        Self {
            estate_id: 1,
            banned_user: Uuid::nil(),
            banning_user: Uuid::nil(),
            ban_time: 0,
            host_address: String::new(),
            host_mask: String::new(),
            name_mask: String::new(),
        }
    }

    fn to_map(&self) -> FieldMap {
        let mut map = FieldMap::new();
        map.insert("EstateID".into(), Field::Str(self.estate_id.to_string()));
        map.insert("BannedUserID".into(), uuid(self.banned_user));
        map.insert("BanningUserID".into(), uuid(self.banning_user));
        map.insert("BanTime".into(), Field::Int(self.ban_time));
        map.insert(
            "BannedHostAddress".into(),
            Field::Str(self.host_address.clone()),
        );
        map.insert(
            "BannedHostIPMask".into(),
            Field::Str(self.host_mask.clone()),
        );
        map.insert(
            "BannedHostNameMask".into(),
            Field::Str(self.name_mask.clone()),
        );
        map
    }
}

/// The 28 stored settings, the six id lists and the bans.
#[derive(Clone, Debug, PartialEq)]
pub struct EstateSettings {
    pub estate_id: u32,
    pub estate_name: String,
    pub allow_landmark: bool,
    pub allow_parcel_changes: bool,
    pub allow_set_home: bool,
    pub parent_estate_id: u32,
    pub billable_factor: f32,
    pub price_per_meter: i32,
    pub redirect_grid_x: i32,
    pub redirect_grid_y: i32,
    pub use_global_time: bool,
    pub fixed_sun: bool,
    pub sun_position: f64,
    pub allow_voice: bool,
    pub allow_direct_teleport: bool,
    pub deny_anonymous: bool,
    pub deny_identified: bool,
    pub deny_transacted: bool,
    pub abuse_email_to_estate_owner: bool,
    pub block_dwell: bool,
    pub estate_skip_scripts: bool,
    pub reset_home_on_teleport: bool,
    pub tax_free: bool,
    pub public_access: bool,
    pub abuse_email: String,
    pub estate_owner: Uuid,
    pub deny_minors: bool,
    /// `AllowEnviromentOverride` in the stores; the property is spelled right.
    pub allow_environment_override: bool,
    pub managers: Vec<Uuid>,
    pub access: Vec<Uuid>,
    pub groups: Vec<Uuid>,
    pub allowed_experiences: Vec<Uuid>,
    pub key_experiences: Vec<Uuid>,
    pub blocked_experiences: Vec<Uuid>,
    pub bans: Vec<EstateBan>,
}

impl Default for EstateSettings {
    fn default() -> Self {
        Self {
            estate_id: 0,
            estate_name: "My Estate".to_string(),
            allow_landmark: true,
            allow_parcel_changes: true,
            allow_set_home: true,
            parent_estate_id: 1,
            billable_factor: 0.0,
            price_per_meter: 1,
            redirect_grid_x: 0,
            redirect_grid_y: 0,
            use_global_time: false,
            fixed_sun: false,
            sun_position: 0.0,
            allow_voice: true,
            allow_direct_teleport: true,
            deny_anonymous: false,
            deny_identified: false,
            deny_transacted: false,
            abuse_email_to_estate_owner: false,
            block_dwell: false,
            estate_skip_scripts: false,
            reset_home_on_teleport: false,
            tax_free: false,
            public_access: true,
            abuse_email: String::new(),
            estate_owner: Uuid::nil(),
            deny_minors: false,
            allow_environment_override: false,
            managers: Vec::new(),
            access: Vec::new(),
            groups: Vec::new(),
            allowed_experiences: Vec::new(),
            key_experiences: Vec::new(),
            blocked_experiences: Vec::new(),
            bans: Vec::new(),
        }
    }
}

/// A form the constructor throws on. The handler does not catch it, so the
/// server answers 500 with an empty body.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("estate form field {0} does not parse")]
pub struct FormError(pub String);

impl EstateSettings {
    /// `AddBan` while the stores load bans: managers and access are not loaded
    /// yet, so only the owner counts as having access. The owner's ban is
    /// always kept. Any other id is kept once, and not at all while
    /// `DenyAnonymous` is set (TB213). At most 500.
    pub fn add_loaded_ban(&mut self, ban: EstateBan) {
        let owner = ban.banned_user == self.estate_owner;
        let refused = !owner
            && (self.bans.iter().any(|b| b.banned_user == ban.banned_user) || self.deny_anonymous);
        if !refused && self.bans.len() < MAX_ESTATE_BANS {
            self.bans.push(ban);
        }
    }

    /// `ToMap` in property order.
    pub fn to_map(&self) -> FieldMap {
        let mut map = FieldMap::new();
        let mut put = |key: &str, value: Field| {
            map.insert(key.to_string(), value);
        };
        put("EstateID", Field::Str(self.estate_id.to_string()));
        put("EstateName", Field::Str(self.estate_name.clone()));
        put("AllowLandmark", Field::Bool(self.allow_landmark));
        put("AllowParcelChanges", Field::Bool(self.allow_parcel_changes));
        put("AllowSetHome", Field::Bool(self.allow_set_home));
        put(
            "ParentEstateID",
            Field::Str(self.parent_estate_id.to_string()),
        );
        put(
            "BillableFactor",
            Field::Str(float_text(self.billable_factor)),
        );
        put("PricePerMeter", Field::Int(self.price_per_meter));
        put("RedirectGridX", Field::Int(self.redirect_grid_x));
        put("RedirectGridY", Field::Int(self.redirect_grid_y));
        put("UseGlobalTime", Field::Bool(self.use_global_time));
        put("FixedSun", Field::Bool(self.fixed_sun));
        put("SunPosition", Field::Str(double_text(self.sun_position)));
        put("AllowVoice", Field::Bool(self.allow_voice));
        put(
            "AllowDirectTeleport",
            Field::Bool(self.allow_direct_teleport),
        );
        put("DenyAnonymous", Field::Bool(self.deny_anonymous));
        put("DenyIdentified", Field::Bool(self.deny_identified));
        put("DenyTransacted", Field::Bool(self.deny_transacted));
        put(
            "AbuseEmailToEstateOwner",
            Field::Bool(self.abuse_email_to_estate_owner),
        );
        put("BlockDwell", Field::Bool(self.block_dwell));
        put("EstateSkipScripts", Field::Bool(self.estate_skip_scripts));
        put(
            "ResetHomeOnTeleport",
            Field::Bool(self.reset_home_on_teleport),
        );
        put("TaxFree", Field::Bool(self.tax_free));
        put("PublicAccess", Field::Bool(self.public_access));
        put("AbuseEmail", Field::Str(self.abuse_email.clone()));
        put("EstateOwner", uuid(self.estate_owner));
        put("DenyMinors", Field::Bool(self.deny_minors));
        put(
            "AllowEnvironmentOverride",
            Field::Bool(self.allow_environment_override),
        );
        for (key, list) in [
            ("EstateManagers", &self.managers),
            ("EstateAccess", &self.access),
            ("EstateGroups", &self.groups),
            ("AllowedExperiences", &self.allowed_experiences),
            ("KeyExperiences", &self.key_experiences),
            ("BlockedExperiences", &self.blocked_experiences),
        ] {
            if !list.is_empty() {
                let joined = list
                    .iter()
                    .map(Uuid::to_string)
                    .collect::<Vec<_>>()
                    .join(",");
                put(key, Field::Str(joined));
            }
        }
        if !self.bans.is_empty() {
            let mut bans = FieldMap::new();
            for (index, ban) in self.bans.iter().enumerate() {
                bans.insert(format!("ban{index}"), Field::Map(ban.to_map()));
            }
            put("EstateBans", Field::Map(bans));
        }
        map
    }

    /// `EstateSettings(Dictionary<string, object>)` over a parsed form.
    ///
    /// Keys are property names, matched exactly. A key that is not a property,
    /// or is an `int`, `float` or `double` property, is ignored. `EstateBans`
    /// is LitJson text; text LitJson rejects leaves the bans empty, but the
    /// other fields stay set. A JSON `null` throws.
    pub fn from_form(form: &FieldMap) -> Result<Self, FormError> {
        let mut es = Self::default();
        for (key, value) in form {
            let text = || form_text(value).ok_or_else(|| FormError(key.clone()));
            let flag =
                || text().and_then(|t| parse_dotnet_bool(&t).ok_or_else(|| FormError(key.clone())));
            let id = || text().and_then(|t| parse_uuid(&t).ok_or_else(|| FormError(key.clone())));
            let number =
                || text().and_then(|t| parse_dotnet_u32(&t).ok_or_else(|| FormError(key.clone())));
            let list = || text().and_then(|t| uuid_list(&t).ok_or_else(|| FormError(key.clone())));
            match key.as_str() {
                "EstateID" => es.estate_id = number()?,
                "EstateName" => es.estate_name = text()?,
                "AllowLandmark" => es.allow_landmark = flag()?,
                "AllowParcelChanges" => es.allow_parcel_changes = flag()?,
                "AllowSetHome" => es.allow_set_home = flag()?,
                "ParentEstateID" => es.parent_estate_id = number()?,
                // The setters keep false whatever the form says.
                "UseGlobalTime" | "FixedSun" => {
                    flag()?;
                }
                "AllowVoice" => es.allow_voice = flag()?,
                "AllowDirectTeleport" => es.allow_direct_teleport = flag()?,
                "DenyAnonymous" => es.deny_anonymous = flag()?,
                "DenyIdentified" => es.deny_identified = flag()?,
                "DenyTransacted" => es.deny_transacted = flag()?,
                "AbuseEmailToEstateOwner" => es.abuse_email_to_estate_owner = flag()?,
                "BlockDwell" => es.block_dwell = flag()?,
                "EstateSkipScripts" => es.estate_skip_scripts = flag()?,
                "ResetHomeOnTeleport" => es.reset_home_on_teleport = flag()?,
                "TaxFree" => es.tax_free = flag()?,
                "PublicAccess" => es.public_access = flag()?,
                "AbuseEmail" => es.abuse_email = text()?,
                "EstateOwner" => es.estate_owner = id()?,
                "DenyMinors" => es.deny_minors = flag()?,
                "AllowEnvironmentOverride" => es.allow_environment_override = flag()?,
                "EstateManagers" => es.managers = list()?,
                "EstateAccess" => es.access = list()?,
                "EstateGroups" => es.groups = list()?,
                "AllowedExperiences" => es.allowed_experiences = list()?,
                "KeyExperiences" => es.key_experiences = list()?,
                "BlockedExperiences" => es.blocked_experiences = list()?,
                _ => {}
            }
        }
        if let Some(value) = form.get("EstateBans") {
            match value {
                Field::Str(json) => match bans_from_json(json) {
                    Bans::Parsed(bans) => es.bans = bans,
                    Bans::Rejected => {}
                    Bans::Null => return Err(FormError("EstateBans".to_string())),
                },
                // A `[]` key is a list, which the constructor casts to a map.
                _ => return Err(FormError("EstateBans".to_string())),
            }
        }
        Ok(es)
    }
}

fn uuid(id: Uuid) -> Field {
    Field::Uuid(id.to_string())
}

/// `(string)map[key]`: a list value is not a string and the cast throws.
fn form_text(value: &Field) -> Option<String> {
    match value {
        Field::Str(text) => Some(text.clone()),
        _ => None,
    }
}

/// `string.Split(',')` and `new UUID(e)` for each element. An empty element
/// throws, so an empty value throws too.
fn uuid_list(text: &str) -> Option<Vec<Uuid>> {
    let count = text.split(',').count();
    if count > LIST_ROWS {
        list_limit(count, "estate service form list");
        return None;
    }
    text.split(',').map(parse_uuid).collect()
}

/// .NET white space for `bool.Parse` and the number parsers.
fn dotnet_trim(text: &str) -> &str {
    text.trim_matches(|c: char| c.is_whitespace() || c == '\0')
}

/// `bool.Parse` / `bool.TryParse`: `True` or `False` in any case, with white
/// space and NULs trimmed.
pub fn parse_dotnet_bool(text: &str) -> Option<bool> {
    let trimmed = dotnet_trim(text);
    if trimmed.eq_ignore_ascii_case("true") {
        Some(true)
    } else if trimmed.eq_ignore_ascii_case("false") {
        Some(false)
    } else {
        None
    }
}

/// `int.Parse` / `int.TryParse` with `NumberStyles.Integer`: ASCII white
/// space around, one leading sign, ASCII digits.
pub fn parse_dotnet_i32(text: &str) -> Option<i32> {
    let (negative, digits) = signed_digits(text)?;
    let magnitude: i64 = digits.parse().ok()?;
    let value = if negative { -magnitude } else { magnitude };
    i32::try_from(value).ok()
}

/// `uint.Parse`: as `int.Parse`, and `-0` is zero.
pub fn parse_dotnet_u32(text: &str) -> Option<u32> {
    let (negative, digits) = signed_digits(text)?;
    let magnitude: u64 = digits.parse().ok()?;
    if negative && magnitude != 0 {
        return None;
    }
    u32::try_from(magnitude).ok()
}

fn signed_digits(text: &str) -> Option<(bool, &str)> {
    let trimmed =
        text.trim_matches(|c: char| matches!(c, ' ' | '\t' | '\n' | '\u{b}' | '\u{c}' | '\r'));
    let (negative, digits) = match trimmed.as_bytes().first()? {
        b'-' => (true, &trimmed[1..]),
        b'+' => (false, &trimmed[1..]),
        _ => (false, trimmed),
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    // Leading zeros are allowed; keep the number small enough for u64.
    let digits = digits.trim_start_matches('0');
    if digits.len() > 19 {
        return None;
    }
    Some((negative, if digits.is_empty() { "0" } else { digits }))
}

enum Bans {
    Parsed(Vec<EstateBan>),
    /// LitJson threw; the constructor returns with the bans it had.
    Rejected,
    /// LitJson returned null and `bdata.Count` throws. Ferroan also refuses
    /// more than [`LIST_ROWS`] bans this way.
    Null,
}

/// `JsonMapper.ToObject<Dictionary<string, EstateBan>>`. The outer value is an
/// object of ban objects. Each known property must have the JSON type LitJson
/// can import into it; other properties are skipped.
fn bans_from_json(text: &str) -> Bans {
    let trimmed = text.trim_matches(|c: char| matches!(c, ' ' | '\t' | '\n' | '\r'));
    if trimmed.is_empty() || trimmed == "null" {
        return Bans::Null;
    }
    let Ok(value) = serde_json::from_str::<serde_json::Value>(trimmed) else {
        return Bans::Rejected;
    };
    let serde_json::Value::Object(outer) = value else {
        return Bans::Rejected;
    };
    if outer.len() > LIST_ROWS {
        list_limit(outer.len(), "estate service form bans");
        return Bans::Null;
    }
    let mut bans = Vec::with_capacity(outer.len());
    for (_, inner) in outer {
        let serde_json::Value::Object(fields) = inner else {
            return Bans::Rejected;
        };
        let mut ban = EstateBan::blank();
        for (name, value) in fields {
            if !BAN_KEYS.contains(&name.as_str()) {
                continue;
            }
            let ok = match (name.as_str(), &value) {
                ("EstateID", serde_json::Value::Number(n)) => n
                    .as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .map(|n| ban.estate_id = n)
                    .is_some(),
                ("BanTime", serde_json::Value::Number(n)) => n
                    .as_i64()
                    .and_then(|n| i32::try_from(n).ok())
                    .map(|n| ban.ban_time = n)
                    .is_some(),
                ("BannedUserID", serde_json::Value::String(s)) => {
                    parse_uuid(s).map(|id| ban.banned_user = id).is_some()
                }
                ("BanningUserID", serde_json::Value::String(s)) => {
                    parse_uuid(s).map(|id| ban.banning_user = id).is_some()
                }
                ("BannedHostAddress", serde_json::Value::String(s)) => {
                    ban.host_address = s.clone();
                    true
                }
                ("BannedHostIPMask", serde_json::Value::String(s)) => {
                    ban.host_mask = s.clone();
                    true
                }
                ("BannedHostNameMask", serde_json::Value::String(s)) => {
                    ban.name_mask = s.clone();
                    true
                }
                _ => false,
            };
            if !ok {
                return Bans::Rejected;
            }
        }
        bans.push(ban);
    }
    Bans::Parsed(bans)
}

#[cfg(test)]
mod tests {
    use ferroan_http::{Field, FieldMap};

    use super::{EstateSettings, parse_dotnet_bool, parse_dotnet_i32, parse_dotnet_u32};

    #[test]
    fn dotnet_numbers_and_bools() {
        assert_eq!(parse_dotnet_i32(" +101 "), Some(101));
        assert_eq!(parse_dotnet_i32("-2147483648"), Some(i32::MIN));
        assert_eq!(parse_dotnet_i32("2147483648"), None);
        assert_eq!(parse_dotnet_i32("1e3"), None);
        assert_eq!(parse_dotnet_i32(""), None);
        assert_eq!(parse_dotnet_u32("-0"), Some(0));
        assert_eq!(parse_dotnet_u32("-1"), None);
        assert_eq!(parse_dotnet_u32("0004294967295"), Some(u32::MAX));
        assert_eq!(parse_dotnet_bool(" TRUE\0"), Some(true));
        assert_eq!(parse_dotnet_bool("yes"), None);
        assert_eq!(parse_dotnet_bool("1"), None);
    }

    #[test]
    fn the_form_keeps_defaults_for_numbers_it_does_not_set() {
        let mut form = FieldMap::new();
        form.insert("PricePerMeter".into(), Field::Str("9".into()));
        form.insert("SunPosition".into(), Field::Str("6.25".into()));
        form.insert("FixedSun".into(), Field::Str("True".into()));
        form.insert("EstateName".into(), Field::Str("Kept".into()));
        let es = EstateSettings::from_form(&form).unwrap();
        assert_eq!(es.price_per_meter, 1);
        assert_eq!(es.sun_position, 0.0);
        assert!(!es.fixed_sun);
        assert_eq!(es.estate_name, "Kept");
        form.insert("EstateManagers".into(), Field::Str(String::new()));
        assert!(EstateSettings::from_form(&form).is_err());
    }
}

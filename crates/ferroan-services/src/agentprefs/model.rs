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

/// OpenMetaverse `UUID.TryParse`: skip leading ASCII spaces, then either 36
/// characters with hyphens at indexes 8, 13, 18 and 23, or 32 hex digits.
/// Only ASCII spaces may follow. Braces, a URN and any other whitespace fail.
pub fn parse_uuid(raw: &str) -> Option<Uuid> {
    let rest = raw.trim_start_matches(' ');
    let chars: Vec<char> = rest.chars().collect();
    if chars.len() < 32 {
        return None;
    }
    let hyphenated = chars[8] == '-';
    let body_len = if hyphenated { 36 } else { 32 };
    if chars.len() < body_len {
        return None;
    }
    if hyphenated && (chars[13] != '-' || chars[18] != '-' || chars[23] != '-') {
        return None;
    }
    if chars[body_len..].iter().any(|ch| *ch != ' ') {
        return None;
    }
    let mut body = String::with_capacity(body_len);
    for (index, ch) in chars.into_iter().take(body_len).enumerate() {
        let hyphen_slot = hyphenated && matches!(index, 8 | 13 | 18 | 23);
        if !hyphen_slot && !ch.is_ascii_hexdigit() {
            return None;
        }
        body.push(ch);
    }
    Uuid::parse_str(&body).ok()
}

/// `float.Parse` for en-US and the invariant culture: the six number
/// whitespace characters, a leading sign, and commas anywhere in the integer
/// part after the first digit.
pub fn parse_f32(raw: &str) -> Option<f32> {
    let text = trim_number_whitespace(raw);
    match text.to_ascii_lowercase().as_str() {
        "∞" | "+∞" => return Some(f32::INFINITY),
        "-∞" => return Some(f32::NEG_INFINITY),
        "infinity" | "+infinity" | "-infinity" | "inf" | "+inf" | "-inf" => return None,
        _ => {}
    }
    let collapsed = strip_group_commas(text)?;
    collapsed.parse().ok()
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

/// `float.ToString()` in the en-US general format. Below `1e-4` the spelling
/// is scientific, as in `1E-05`. Negative zero stays `-0`.
pub fn float_text(value: f32) -> String {
    general_number(
        value.is_nan(),
        value.is_infinite(),
        value.is_sign_negative(),
        value == 0.0,
        &format!("{value:?}"),
        &format!("{value}"),
    )
}

/// `double.ToString()` for a value read back from the hover column.
pub fn double_text(value: f64) -> String {
    general_number(
        value.is_nan(),
        value.is_infinite(),
        value.is_sign_negative(),
        value == 0.0,
        &format!("{value:?}"),
        &format!("{value}"),
    )
}

fn general_number(
    nan: bool,
    infinite: bool,
    negative: bool,
    zero: bool,
    debug: &str,
    display: &str,
) -> String {
    if nan {
        return "NaN".to_string();
    }
    if infinite {
        return if negative {
            "-∞".to_string()
        } else {
            "∞".to_string()
        };
    }
    if zero {
        return if negative {
            "-0".to_string()
        } else {
            "0".to_string()
        };
    }
    scientific_below_1e_4(debug).unwrap_or_else(|| display.to_string())
}

/// Rewrite Rust's `1e-5` debug spelling to `1E-05` when the exponent is below -4.
fn scientific_below_1e_4(debug: &str) -> Option<String> {
    let (body, exponent) = debug.split_once('e')?;
    let exponent: i32 = exponent.parse().ok()?;
    if exponent >= -4 {
        return None;
    }
    let mut text = String::from(body);
    text.push('E');
    text.push('-');
    let magnitude = exponent.unsigned_abs();
    if magnitude < 10 {
        text.push('0');
    }
    text.push_str(&magnitude.to_string());
    Some(text)
}

fn trim_number_whitespace(raw: &str) -> &str {
    raw.trim_matches(|ch: char| matches!(ch, ' ' | '\t' | '\n' | '\u{000B}' | '\u{000C}' | '\r'))
}

/// Drop commas in the integer part. A comma before the first digit, or after
/// the decimal point or exponent marker, is rejected.
fn strip_group_commas(text: &str) -> Option<String> {
    if !text.contains(',') {
        return Some(text.to_string());
    }
    let mut out = String::with_capacity(text.len());
    let mut saw_digit = false;
    let mut past_integer = false;
    let mut chars = text.chars();
    if let Some(sign) = chars.next() {
        if matches!(sign, '+' | '-') {
            out.push(sign);
        } else if sign == ',' {
            return None;
        } else {
            push_number_char(sign, &mut out, &mut saw_digit, &mut past_integer);
        }
    }
    for ch in chars {
        if ch == ',' {
            if !saw_digit || past_integer {
                return None;
            }
            continue;
        }
        push_number_char(ch, &mut out, &mut saw_digit, &mut past_integer);
    }
    if saw_digit { Some(out) } else { None }
}

fn push_number_char(ch: char, out: &mut String, saw_digit: &mut bool, past_integer: &mut bool) {
    if matches!(ch, '.' | 'e' | 'E') {
        *past_integer = true;
    }
    if ch.is_ascii_digit() {
        *saw_digit = true;
    }
    out.push(ch);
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

    #[test]
    fn uuid_syntax_matches_openmetaverse() {
        let id = "11111111-1111-4111-8111-111111111111";
        assert_eq!(
            parse_uuid(id).map(|id| id.to_string()),
            Some(id.to_string())
        );
        assert_eq!(
            parse_uuid(&format!("  {id}  ")).map(|id| id.to_string()),
            Some(id.to_string())
        );
        assert_eq!(
            parse_uuid("11111111111141118111111111111111").map(|id| id.to_string()),
            Some(id.to_string())
        );
        assert!(parse_uuid(&format!("{{{id}}}")).is_none());
        assert!(parse_uuid(&format!("\t{id}")).is_none());
        assert!(parse_uuid(&format!("\u{00a0}{id}")).is_none());
        assert!(parse_uuid(&format!("urn:uuid:{id}")).is_none());
        assert!(parse_uuid(&format!("{id}\n")).is_none());
    }

    #[test]
    fn hover_height_matches_runtime_general_format() {
        assert_eq!(parse_f32("1,234.5"), Some(1234.5));
        assert_eq!(parse_f32("1,23"), Some(123.0));
        assert_eq!(parse_f32("1,,234"), Some(1234.0));
        assert_eq!(parse_f32("1,234,"), Some(1234.0));
        assert_eq!(parse_f32("+1,234.5"), Some(1234.5));
        assert_eq!(parse_f32(" 1,234.5\t"), Some(1234.5));
        assert!(parse_f32(",123").is_none());
        assert!(parse_f32("1,234.5,6").is_none());
        assert!(parse_f32("1.5e1,2").is_none());
        assert_eq!(parse_f32("1,234e2"), Some(123400.0));
        assert!(parse_f32("\u{00a0}1").is_none());
        assert!(parse_f32("infinity").is_none());
        assert_eq!(parse_f32("∞"), Some(f32::INFINITY));
        assert_eq!(parse_f32("-∞"), Some(f32::NEG_INFINITY));
        assert_eq!(float_text(f32::INFINITY), "∞");
        assert_eq!(float_text(f32::NEG_INFINITY), "-∞");
        assert!(parse_f32("NaN").is_some_and(f32::is_nan));
        let small = parse_f32("0.00001").expect("small");
        assert_eq!(float_text(small), "1E-05");
        assert_eq!(float_text(parse_f32("1,234.5").expect("grouped")), "1234.5");
        assert_eq!(float_text(-0.0), "-0");
        assert_eq!(float_text(0.0), "0");
        assert_eq!(float_text(1.25), "1.25");
        assert_eq!(float_text(-0.5), "-0.5");
        assert_eq!(float_text(0.0001), "0.0001");
        assert_eq!(double_text("1E-05".parse().expect("double")), "1E-05");
        assert_eq!(double_text("-0".parse().expect("neg zero")), "-0");
        assert_eq!(double_text(1234.5), "1234.5");
    }
}

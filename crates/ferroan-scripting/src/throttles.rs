// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The engine's two anti-abuse switches the Q348 format-string row reads:
//! `[InWorldz.Phlox] FormatStringThrottle` (`iwFormatString`'s 100 ms) and
//! `[InWorldz.Phlox] ChatThrottle` (the 15 ms the over-limit shout's
//! `ChatSleep` takes).
//!
//! The pin reads both in `PhloxEngine.Initialise`
//! (`PhloxEngine.cs` 304 and 310), default `true`
//! (`PhloxEngine.cs` 185 and 203-204), through Nini's `GetBoolean`, which
//! raises on a value that is neither `true` nor `false` — the same raise the
//! OSSL gate's booleans make (`OsslGate.cs` 94-95), and the same refusal
//! shape [`crate::ossl_gate::OsslConfigError::Boolean`] answers. A region
//! whose section holds a bad boolean does not start, as the pin's
//! `Initialise` throws out of the module and the region does not start
//! (`RegionModulesControllerPlugin.cs` 401, no catch).
//!
//! Without the `[InWorldz.Phlox]` section the pin's `Initialise` returns
//! before either read (`PhloxEngine.cs` 252-256), so both properties keep
//! their `true` initializers; this reads them the same way. `ChatThrottle`
//! is read here because the format row's over-limit path takes its 15 ms
//! under it; the chat-throttle row that gives `llSay` its pause consumes the
//! same value.

use std::fmt;

use ferroan_config::Config;

use crate::ossl_gate::dotnet_bool;

/// The two switches, read once where the pin reads them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EngineThrottles {
    /// `[InWorldz.Phlox] FormatStringThrottle`, default `true`
    /// (`PhloxEngine.cs` 203-204, 310): `iwFormatString`'s 100 ms when the
    /// clock moves during a replacement.
    pub format_string_throttle: bool,
    /// `[InWorldz.Phlox] ChatThrottle`, default `true`
    /// (`PhloxEngine.cs` 185, 304): the 15 ms `ChatSleep` after a shout,
    /// and (for the chat row) after every say.
    pub chat_throttle: bool,
}

impl EngineThrottles {
    /// The pin's defaults: both switches on.
    #[must_use]
    pub const fn defaults() -> Self {
        Self {
            format_string_throttle: true,
            chat_throttle: true,
        }
    }

    /// Read the two keys from the region's resolved configuration, with
    /// Nini's `GetBoolean` semantics.
    ///
    /// # Errors
    ///
    /// [`EngineThrottleError::Boolean`] when a key holds a value that is
    /// neither `true` nor `false`, case-insensitive, after the trim — the
    /// pin's `Initialise` throws there and the region does not start.
    pub fn from_config(config: &Config) -> Result<Self, EngineThrottleError> {
        let has_section = config.section_names().any(|name| name == "InWorldz.Phlox");
        if !has_section {
            return Ok(Self::defaults());
        }
        let keys: Vec<(String, String)> = config
            .keys("InWorldz.Phlox")
            .map(|(key, value)| (key.to_owned(), value.to_owned()))
            .collect();
        Ok(Self {
            format_string_throttle: boolean(&keys, "FormatStringThrottle")?,
            chat_throttle: boolean(&keys, "ChatThrottle")?,
        })
    }
}

fn boolean(keys: &[(String, String)], key: &'static str) -> Result<bool, EngineThrottleError> {
    match keys.iter().find(|(name, _)| name == key) {
        None => Ok(true),
        Some((_, value)) => dotnet_bool(value).ok_or_else(|| EngineThrottleError::Boolean {
            section: "InWorldz.Phlox".to_owned(),
            key,
            value: value.clone(),
        }),
    }
}

/// The reader's structured error, shaped as the OSSL gate's boolean error is
/// (`OsslGate.cs` 94-95 raises the same Nini exception for the same reason).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineThrottleError {
    /// The key holds neither `true` nor `false`, case-insensitive.
    Boolean {
        /// The section the pin reads: `InWorldz.Phlox`.
        section: String,
        /// `FormatStringThrottle` or `ChatThrottle`.
        key: &'static str,
        /// The stored value.
        value: String,
    },
}

impl fmt::Display for EngineThrottleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Boolean {
                section,
                key,
                value,
            } => {
                write!(
                    f,
                    "[{section}] {key}: expected true or false, got {value:?}"
                )
            }
        }
    }
}

impl std::error::Error for EngineThrottleError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_hold_without_the_section() {
        let config = Config::parse("[Startup]\nSomething = 1\n").expect("parses");
        assert_eq!(
            EngineThrottles::from_config(&config).expect("reads"),
            EngineThrottles::defaults()
        );
    }

    #[test]
    fn the_section_reads_both_keys() {
        let config = Config::parse(
            "[InWorldz.Phlox]\nEnabled = true\nFormatStringThrottle = false\nChatThrottle = FALSE\n",
        )
        .expect("parses");
        let throttles = EngineThrottles::from_config(&config).expect("reads");
        assert!(!throttles.format_string_throttle);
        // The upper-case `FALSE` reads as false: Nini's `GetBoolean` is
        // case-insensitive after the trim, and so is the read.
        assert!(!throttles.chat_throttle);
        let config = Config::parse("[InWorldz.Phlox]\nChatThrottle = true\n").expect("parses");
        let throttles = EngineThrottles::from_config(&config).expect("reads");
        assert!(throttles.format_string_throttle);
        assert!(throttles.chat_throttle);
    }

    #[test]
    fn a_bad_boolean_is_an_error() {
        for key in ["FormatStringThrottle", "ChatThrottle"] {
            let config =
                Config::parse(&format!("[InWorldz.Phlox]\n{key} = yes\n")).expect("parses");
            match EngineThrottles::from_config(&config) {
                Err(EngineThrottleError::Boolean {
                    section,
                    key: k,
                    value,
                }) => {
                    assert_eq!(section, "InWorldz.Phlox");
                    assert_eq!(k, key);
                    assert_eq!(value, "yes");
                }
                other => panic!("{key} answered {other:?}"),
            }
        }
    }
}

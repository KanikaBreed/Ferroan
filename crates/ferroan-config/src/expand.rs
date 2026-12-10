// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! `${Section|key}` and `${key}` substitution, in Nini's single pass.
//!
//! `ConfigSourceBase.Expand` writes each value back as it goes, so a later
//! key sees earlier substitutions. A replacement is inserted raw and the
//! scan starts again, which is how a forward reference still resolves.
//! Nini has no iteration cap and no size cap. A value that expands to itself
//! would loop, so this pass stops at [`EXPAND_STEPS`]. A substitution whose
//! next string would pass [`MAX_TEXT`] is refused before that string is
//! allocated (`config.expand-bytes`).
//!
//! The step count alone does not bound the work: one step scans the whole value
//! and builds the whole next one, so a value that substitutes back and forth
//! keeps every step's result near [`MAX_TEXT`] and 4,096 of them walk it
//! 4,096 times. [`EXPAND_WORK_BYTES`] charges each step the bytes it reads and
//! writes and refuses the pass when the total runs out (`config.expand-work`).

use crate::error::ConfigError;
use crate::parse::{Config, MAX_TEXT};

const EXPAND_STEPS: usize = 4_096;

/// Bytes of substitution work one [`Config::expand`] call may spend: the bytes
/// its steps scan plus the bytes the replacements they write contribute.
///
/// The step cap bounds how often a value is walked, not how long it is. A
/// 15 MiB value whose token is replaced by another token, forever, spends
/// 4,096 steps at 15 MiB each: 213 s on the debug build before the step cap
/// finally refused it (Q587, `docs/found/Q587.md`). 64 MiB is four
/// [`MAX_TEXT`] values substituted once each, so a whole configuration may
/// spend as much substitution work as four maximum-size INI files and no more.
const EXPAND_WORK_BYTES: u64 = 64 * 1024 * 1024;

/// The substitution work one [`Config::expand`] call has spent.
struct Work {
    spent: u64,
}

impl Work {
    const fn new() -> Self {
        Self { spent: 0 }
    }

    /// Charges `bytes` before the work that reads or writes them.
    fn charge(&mut self, bytes: u64) -> Result<(), ConfigError> {
        match self.spent.checked_add(bytes) {
            Some(total) if total <= EXPAND_WORK_BYTES => {
                self.spent = total;
                Ok(())
            }
            Some(total) => Err(expansion_work(total)),
            None => Err(expansion_work(u64::MAX)),
        }
    }
}

fn expansion_work(observed: u64) -> ConfigError {
    ferroan_diag::refuse(
        ferroan_diag::CONFIG_EXPAND_WORK,
        ferroan_diag::Kind::Hard,
        EXPAND_WORK_BYTES,
        observed,
        "config.expand",
    );
    ConfigError::Limit {
        what: "expansion work",
    }
}

/// The step cap's refusal. A value that stays inside both byte bounds and never
/// closes is the one case only this bound can stop.
fn expansion_steps() -> ConfigError {
    ferroan_diag::refuse(
        ferroan_diag::CONFIG_EXPAND_STEPS,
        ferroan_diag::Kind::Hard,
        EXPAND_STEPS as u64,
        EXPAND_STEPS as u64,
        "config.expand",
    );
    ConfigError::Limit {
        what: "expansion steps",
    }
}

impl Config {
    /// Substitutes `${...}` in every value. See the module comment.
    pub fn expand(&mut self) -> Result<(), ConfigError> {
        let mut work = Work::new();
        for section_index in 0..self.section_count() {
            for key_index in 0..self.key_count(section_index) {
                let key_name = self.key_name(section_index, key_index).to_string();
                let mut result = self.key_value(section_index, key_index).to_string();
                let mut capped = true;
                for _ in 0..EXPAND_STEPS {
                    // The two searches and the search text are all linear in the
                    // value, so they are charged together, before they run.
                    work.charge(result.len() as u64)?;
                    let Some(start) = result.find("${") else {
                        capped = false;
                        break;
                    };
                    let Some(relative_end) = result[start + 2..].find('}') else {
                        capped = false;
                        break;
                    };
                    let end = start + 2 + relative_end;
                    let search = result[start + 2..end].to_string();
                    if search == key_name {
                        return Err(ConfigError::ExpandSelf { key: key_name });
                    }
                    let replacement = self.expand_value(section_index, &search)?;
                    let token = format!("${{{search}}}");
                    // Charged before `substitute` scans the value and builds the
                    // next one.
                    work.charge(replacement.len() as u64)?;
                    result = substitute(&result, &token, &replacement)?;
                }
                if capped && closed_pair_remains(&result) {
                    return Err(expansion_steps());
                }
                self.set_key_value(section_index, key_index, result);
            }
        }
        Ok(())
    }

    fn expand_value(&self, section_index: usize, search: &str) -> Result<String, ConfigError> {
        let mut parts = search.split('|');
        let first = parts.next().unwrap_or("");
        if parts.next().is_none() {
            let section_name = self.section_name_at(section_index);
            return self
                .get(&section_name, search)
                .map(str::to_string)
                .ok_or_else(|| ConfigError::ExpandKey {
                    key: search.to_string(),
                });
        }
        // Nini keeps only the first two pieces. `${Section|key|ignored}` looks up key.
        let section_name = first.to_string();
        let key_name = search.split('|').nth(1).unwrap_or("").to_string();
        if self.section_index(&section_name).is_none() {
            return Err(ConfigError::ExpandSection {
                section: section_name,
            });
        }
        self.get(&section_name, &key_name)
            .map(str::to_string)
            .ok_or(ConfigError::ExpandKey { key: key_name })
    }

    fn section_name_at(&self, index: usize) -> String {
        self.section_names().nth(index).unwrap_or("").to_string()
    }
}

/// Inserts `replacement` for every non-overlapping `token`, as `str::replace` does.
/// The next length is checked before that string is allocated.
fn substitute(result: &str, token: &str, replacement: &str) -> Result<String, ConfigError> {
    debug_assert!(!token.is_empty());
    let observed = match replaced_len(result, token, replacement) {
        Some(len) if len <= MAX_TEXT => {
            return Ok(result.replace(token, replacement));
        }
        Some(len) => len as u64,
        None => u64::MAX,
    };
    ferroan_diag::refuse(
        ferroan_diag::CONFIG_EXPAND_BYTES,
        ferroan_diag::Kind::Hard,
        MAX_TEXT as u64,
        observed,
        "config.expand",
    );
    Err(ConfigError::Limit {
        what: "expansion bytes",
    })
}

/// Byte length of `result` after replacing every non-overlapping `token`.
fn replaced_len(result: &str, token: &str, replacement: &str) -> Option<usize> {
    if token.is_empty() {
        return None;
    }
    let count = result.matches(token).count();
    let removed = count.checked_mul(token.len())?;
    let added = count.checked_mul(replacement.len())?;
    result.len().checked_sub(removed)?.checked_add(added)
}

fn closed_pair_remains(value: &str) -> bool {
    let Some(start) = value.find("${") else {
        return false;
    };
    value[start + 2..].contains('}')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nini_forward_reference_becomes_the_looked_up_text() {
        let mut config =
            Config::parse("[section]\nother=hello\nkey=${other}\ncopy=${section|key}\n")
                .expect("parse");
        config.expand().expect("expand");
        assert_eq!(config.get("section", "key"), Some("hello"));
        assert_eq!(config.get("section", "copy"), Some("hello"));
    }

    #[test]
    fn same_key_token_is_expand_self() {
        let mut config = Config::parse("[section]\nkey=${key}\n").expect("parse");
        let error = config.expand().expect_err("self");
        assert_eq!(error, ConfigError::ExpandSelf { key: "key".into() });
    }

    /// F034. The search string is `section|key`, so Nini's self-check does not
    /// fire, and each replacement reinserts both tokens. The recorded input is
    /// the 45 bytes that asked for a 4,563,402,740-byte allocation.
    #[test]
    fn f034_expand_alloc() {
        let text = include_str!("../tests/findings/F034.hex");
        let bytes = decode_hex(text);
        let text = std::str::from_utf8(&bytes).expect("utf-8");
        let mut config = Config::parse(text).expect("parse");
        let error = config.expand().expect_err("limit");
        assert_eq!(
            error,
            ConfigError::Limit {
                what: "expansion bytes"
            }
        );
        assert!(
            ferroan_diag::metrics().contains(
                "ferroan_limit_hits_total{limit=\"config.expand-bytes\",action=\"refuse\"}"
            )
        );
    }

    fn decode_hex(text: &str) -> Vec<u8> {
        let hex: String = text.chars().filter(|item| !item.is_whitespace()).collect();
        assert_eq!(hex.len() % 2, 0);
        (0..hex.len())
            .step_by(2)
            .map(|index| u8::from_str_radix(&hex[index..index + 2], 16).expect("hex"))
            .collect()
    }
}

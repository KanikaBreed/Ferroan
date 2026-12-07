// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Replace secrets before any line is written. Short values are ignored so a
//! circuit code cannot wipe a timestamp, and a general secret must be at least
//! 8 characters.
//!
//! A login holds its session id, secure session id, circuit code and seed path
//! in [`SessionSecrets`]. Dropping that value forgets them. The same text
//! shared by two live sessions stays until the last one drops. The list stops
//! at [`MAX_SECRETS`]; a distinct secret past that is not stored and the miss
//! is `log.redact-secrets`. `ferroan-region` checks that this bound still
//! covers every ordinary root and every bypass root, including one
//! overlapping replacement.
//!
//! A formatted record past [`MAX_RECORD_BYTES`] is replaced with
//! [`OMISSION`] and is not copied. A replacement or a scrub that would grow
//! past that budget is not built either. That is `log.record-bytes`.

use std::sync::Mutex;

use ferroan_diag::{Action, Hit, Kind, LOG_RECORD_BYTES, REDACT_SECRETS};

const REPLACEMENT: &str = "[redacted]";
const CAPABILITY: &str = "[redacted-capability]";
/// Ordinary roots plus staff and god bypass roots, each overlapping one
/// replacement, times the four login secrets (session id, secure session id,
/// circuit code, seed path). `ferroan-region` asserts this equals
/// `(ROOT_AGENT_LIMIT + ROOT_BYPASS_LIMIT) * 2 * 4`.
pub const MAX_SECRETS: usize = 488;
/// `log.record-bytes`. One formatted record, including redaction output.
pub(crate) const MAX_RECORD_BYTES: usize = 16 * 1024;
/// Written in place of a record or field that does not fit [`MAX_RECORD_BYTES`].
pub(crate) const OMISSION: &str = "[omitted]";

pub(crate) fn note_record_bytes(observed: usize) {
    ferroan_diag::hit(&Hit {
        id: LOG_RECORD_BYTES,
        kind: Kind::Hard,
        configured: MAX_RECORD_BYTES as u64,
        observed: u64::try_from(observed).unwrap_or(u64::MAX),
        action: Action::Truncate,
        route: "log",
        agent_id: None,
    });
}

struct Entry {
    text: String,
    holders: u32,
}

static SECRETS: Mutex<Vec<Entry>> = Mutex::new(Vec::new());

pub fn register_secret(secret: &str) {
    let _stored = remember(secret, 8);
}

pub fn register_circuit_code(code: u32) {
    let text = code.to_string();
    let _stored = remember(&text, 6);
}

/// Secrets remembered for one region session. Dropping it releases that
/// session's hold. Do not log this value.
#[derive(Default)]
pub struct SessionSecrets {
    held: Vec<String>,
}

impl SessionSecrets {
    /// `seed_path` is the seed capability path registered for this login,
    /// including the `/CAPS/` prefix.
    pub fn login(
        session_id: &str,
        secure_session_id: &str,
        circuit_code: u32,
        seed_path: &str,
    ) -> Self {
        let mut secrets = Self { held: Vec::new() };
        secrets.hold(session_id, 8);
        secrets.hold(secure_session_id, 8);
        secrets.hold(&circuit_code.to_string(), 6);
        secrets.hold(seed_path, 8);
        secrets
    }

    fn hold(&mut self, secret: &str, min: usize) {
        let secret = secret.trim();
        if remember(secret, min) {
            self.held.push(secret.to_owned());
        }
    }
}

impl Drop for SessionSecrets {
    fn drop(&mut self) {
        for secret in self.held.drain(..) {
            release(&secret);
        }
    }
}

/// Returns whether `secret` is now held. A value already in the list gains
/// another holder and does not take a new slot.
fn remember(secret: &str, min: usize) -> bool {
    let secret = secret.trim();
    if secret.len() < min || secret.len() > 2048 {
        return false;
    }
    let mut guard = SECRETS.lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(entry) = guard.iter_mut().find(|entry| entry.text == secret) {
        entry.holders = entry.holders.saturating_add(1);
        return true;
    }
    if guard.len() >= MAX_SECRETS {
        let observed = (guard.len() as u64).saturating_add(1);
        drop(guard);
        ferroan_diag::refuse(
            REDACT_SECRETS,
            Kind::Hard,
            MAX_SECRETS as u64,
            observed,
            "log",
        );
        return false;
    }
    guard.push(Entry {
        text: secret.to_owned(),
        holders: 1,
    });
    guard.sort_by_key(|entry| std::cmp::Reverse(entry.text.len()));
    true
}

fn release(secret: &str) {
    let mut guard = SECRETS.lock().unwrap_or_else(|poison| poison.into_inner());
    let Some(pos) = guard.iter().position(|entry| entry.text == secret) else {
        return;
    };
    if guard[pos].holders <= 1 {
        guard.remove(pos);
    } else {
        guard[pos].holders -= 1;
    }
}

/// Replace secrets, query passwords and capability URLs in one formatted log line.
///
/// The input is copied only when it already fits [`MAX_RECORD_BYTES`]. Each
/// replacement and each scrub is measured first. A result that would grow past
/// the budget is [`OMISSION`] and the larger string is not built. Callers pass
/// text this process already composed: `Hub::emit`, the login-span line, and
/// the diagnostics redactor. `scrub_queries` and `scrub_capabilities` run only
/// on that copy.
pub fn redact(text: &str) -> String {
    match redact_within(text, MAX_RECORD_BYTES) {
        Ok(out) => out,
        Err(observed) => {
            note_record_bytes(observed);
            OMISSION.to_owned()
        }
    }
}

/// Redact one JSON member value before it is encoded. A member whose name is a
/// recognized credential name (see [`is_credential_name`]) has its whole
/// non-empty value replaced. Any other value gets the same secret, query
/// password and capability URL scrubbing as a plain line. Nothing is built
/// past `limit` bytes; `Err` carries the size the result would have reached,
/// and the caller reports it.
pub(crate) fn redact_value(key: &str, value: &str, limit: usize) -> Result<String, usize> {
    if is_credential_name(key) && !value.is_empty() {
        return if REPLACEMENT.len() > limit {
            Err(REPLACEMENT.len())
        } else {
            Ok(REPLACEMENT.to_owned())
        };
    }
    redact_within(value, limit)
}

fn redact_within(text: &str, limit: usize) -> Result<String, usize> {
    if text.len() > limit {
        return Err(text.len());
    }
    let guard = SECRETS.lock().unwrap_or_else(|poison| poison.into_inner());
    let mut out = text.to_owned();
    for secret in guard.iter() {
        if !out.contains(&secret.text) {
            continue;
        }
        let next = expanded_len(&out, &secret.text, REPLACEMENT);
        if next > limit {
            return Err(next);
        }
        out = out.replace(&secret.text, REPLACEMENT);
    }
    drop(guard);
    let out = scrub_queries(&out, limit)?;
    scrub_capabilities(&out, limit)
}

fn expanded_len(text: &str, from: &str, to: &str) -> usize {
    if from.is_empty() {
        return text.len();
    }
    let count = text.matches(from).count();
    text.len()
        .saturating_sub(count.saturating_mul(from.len()))
        .saturating_add(count.saturating_mul(to.len()))
}

fn collect_bounded(
    limit: usize,
    mut walk: impl FnMut(&mut dyn FnMut(&[u8])) -> usize,
) -> Result<String, usize> {
    let len = walk(&mut |_| {});
    if len > limit {
        return Err(len);
    }
    let mut out = Vec::with_capacity(len);
    let written = walk(&mut |chunk| out.extend_from_slice(chunk));
    if written != len || out.len() != len {
        return Err(written.max(len).max(limit.saturating_add(1)));
    }
    String::from_utf8(out).map_err(|_| limit.saturating_add(1))
}

/// Called only from `redact_within`, on the copy of one formatted log line or
/// one member value.
fn scrub_queries(text: &str, limit: usize) -> Result<String, usize> {
    collect_bounded(limit, |piece| query_pieces(text, piece))
}

fn query_pieces(text: &str, mut piece: impl FnMut(&[u8])) -> usize {
    let bytes = text.as_bytes();
    let mut len = 0usize;
    let mut index = 0;
    while index < bytes.len() {
        if let Some(skip) = query_key(bytes, index) {
            let key = &bytes[index..skip];
            len = len.saturating_add(key.len());
            piece(key);
            index = query_value(bytes, skip, &mut len, &mut piece);
        } else {
            len = len.saturating_add(1);
            piece(&bytes[index..index + 1]);
            index += 1;
        }
    }
    len
}

/// A query value runs to `&` or whitespace. A non-empty one is replaced.
fn query_value(
    bytes: &[u8],
    start: usize,
    len: &mut usize,
    piece: &mut impl FnMut(&[u8]),
) -> usize {
    let mut index = start;
    while index < bytes.len() && bytes[index] != b'&' && !bytes[index].is_ascii_whitespace() {
        index += 1;
    }
    if start != index {
        *len = len.saturating_add(REPLACEMENT.len());
        piece(REPLACEMENT.as_bytes());
    }
    index
}

const QUERY_NAMES: &[&[u8]] = &[b"password", b"pass", b"consolepass"];

/// Credential member names, compared without case. The compound names are the
/// password settings Pin9 reads (`HttpAuthPassword` through
/// `BasicHttpAuthentication`, `DefaultEstateOwnerPassword`, `ConsolePass`,
/// `ManagedStatsRemoteFetchPassword`, `CertPassword`, `outputCertPassword`,
/// `RobustCertPassword`, and `RegionServer.ini.example`'s
/// `ClientCertPassword` and `CACertPassword`). They are listed one by one: a
/// suffix rule would also hide packet counts such as `ParcelBuyPass` and
/// `ChatPass`.
const CREDENTIAL_NAMES: &[&[u8]] = &[
    b"password",
    b"pass",
    b"consolepass",
    b"httpauthpassword",
    b"defaultestateownerpassword",
    b"managedstatsremotefetchpassword",
    b"certpassword",
    b"outputcertpassword",
    b"robustcertpassword",
    b"clientcertpassword",
    b"cacertpassword",
];

/// Whether a JSON member name is a credential: one of [`CREDENTIAL_NAMES`]
/// exactly, or one of them after a `_`, `.` or `-` (`user_password`,
/// `console.pass`, `Groups.HttpAuthPassword`). `compass`, `bypass`,
/// `ParcelBuyPass` and `ChatPass` are ordinary names.
fn is_credential_name(key: &str) -> bool {
    let key = key.as_bytes();
    CREDENTIAL_NAMES.iter().any(|name| {
        if key.len() < name.len() || !key[key.len() - name.len()..].eq_ignore_ascii_case(name) {
            return false;
        }
        let head = key.len() - name.len();
        head == 0 || matches!(key[head - 1], b'_' | b'.' | b'-')
    })
}

fn query_key(bytes: &[u8], index: usize) -> Option<usize> {
    for name in QUERY_NAMES {
        let end = index + name.len();
        if end < bytes.len() && bytes[index..end].eq_ignore_ascii_case(name) && bytes[end] == b'=' {
            return Some(end + 1);
        }
    }
    None
}

/// Called only from `redact_within`, after `scrub_queries`.
fn scrub_capabilities(text: &str, limit: usize) -> Result<String, usize> {
    collect_bounded(limit, |piece| capability_pieces(text, piece))
}

fn capability_pieces(text: &str, mut piece: impl FnMut(&[u8])) -> usize {
    let bytes = text.as_bytes();
    let mut len = 0usize;
    let mut index = 0;
    while index < bytes.len() {
        if let Some(end) = capability_at(bytes, index) {
            len = len.saturating_add(CAPABILITY.len());
            piece(CAPABILITY.as_bytes());
            index = end;
            continue;
        }
        len = len.saturating_add(1);
        piece(&bytes[index..index + 1]);
        index += 1;
    }
    len
}

fn capability_at(bytes: &[u8], index: usize) -> Option<usize> {
    let rest = &bytes[index..];
    let scheme = if rest.len() >= 8 && rest[..8].eq_ignore_ascii_case(b"https://") {
        8
    } else if rest.len() >= 7 && rest[..7].eq_ignore_ascii_case(b"http://") {
        7
    } else {
        return None;
    };
    let mut end = scheme;
    while end < rest.len()
        && !rest[end].is_ascii_whitespace()
        && rest[end] != b'"'
        && rest[end] != b'\''
    {
        end += 1;
    }
    let url = &rest[..end];
    if url
        .windows(6)
        .any(|window| window.eq_ignore_ascii_case(b"/CAPS/"))
    {
        Some(index + end)
    } else {
        None
    }
}

#[cfg(test)]
fn secret_count() -> usize {
    SECRETS
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .len()
}

#[cfg(test)]
pub(crate) fn test_secret_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|poison| poison.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_queries_and_capability_urls_are_removed() {
        let _hold = test_secret_lock();
        register_secret("session-secret-value");
        register_secret("short");
        register_circuit_code(12);
        register_circuit_code(987654);
        let line = redact(
            "sees short and code 12 and session-secret-value and 987654 password=keep-me-out pass=also-hidden http://127.0.0.1/CAPS/abc/seed",
        );
        assert!(line.contains("short"));
        assert!(line.contains("code 12"));
        assert!(!line.contains("session-secret-value"));
        assert!(!line.contains("987654"));
        assert!(line.contains("[redacted]"));
        assert!(!line.contains("keep-me-out"));
        assert!(!line.contains("also-hidden"));
        assert!(line.contains("[redacted-capability]"));
        assert!(!line.contains("/CAPS/"));
    }

    #[test]
    fn credential_member_names_are_matched_explicitly() {
        for name in [
            "password",
            "Password",
            "pass",
            "consolepass",
            "user_password",
            "console.pass",
            "grid-pass",
            "HttpAuthPassword",
            "DefaultEstateOwnerPassword",
            "ConsolePass",
            "ManagedStatsRemoteFetchPassword",
            "CertPassword",
            "outputCertPassword",
            "RobustCertPassword",
            "ClientCertPassword",
            "CACertPassword",
            "Groups.HttpAuthPassword",
        ] {
            assert!(is_credential_name(name), "{name}");
        }
        for name in [
            "compass",
            "bypass",
            "passage",
            "region_name",
            "passwords",
            "BYPASS",
            "Compass",
            "ParcelBuyPass",
            "ChatPass",
            "AllowSetPassword",
            "",
        ] {
            assert!(!is_credential_name(name), "{name}");
        }
        let _hold = test_secret_lock();
        assert_eq!(redact_value("compass", "north", 64).as_deref(), Ok("north"));
        assert_eq!(
            redact_value("password", "two words", 64).as_deref(),
            Ok(REPLACEMENT)
        );
        assert_eq!(redact_value("password", "", 64).as_deref(), Ok(""));
        assert_eq!(redact_value("password", "x", 2), Err(REPLACEMENT.len()));
        assert_eq!(
            redact_value("note", "see password=hidden", 64).as_deref(),
            Ok("see password=[redacted]")
        );
    }

    #[test]
    fn a_closed_session_forgets_its_secrets_and_the_list_is_bounded() {
        let _hold = test_secret_lock();
        let shared = "shared-session-eeeeffff";
        let secure = "secure-close-ccccdddd";
        let path = "/CAPS/close-path-eeee/";
        let first = SessionSecrets::login(shared, secure, 424242, path);
        let second = SessionSecrets::login(shared, "other-secure-gggghhhh", 100000, path);
        assert!(!redact(shared).contains(shared));
        assert!(!redact(secure).contains(secure));
        assert!(!redact("424242").contains("424242"));
        assert!(!redact("100000").contains("100000"));
        assert!(redact("sees 99999 intact").contains("99999"));
        drop(first);
        assert!(
            !redact(shared).contains(shared),
            "the other session still holds it"
        );
        assert!(redact(secure).contains(secure));
        assert!(redact("code 424242").contains("424242"));
        assert!(!redact("100000").contains("100000"));
        drop(second);
        assert!(redact(shared).contains(shared));
        assert!(redact("100000").contains("100000"));

        let start = secret_count();
        let hits_before = refuse_hits(REDACT_SECRETS);
        let mut held = Vec::new();
        let mut refused = None;
        for n in 0..(MAX_SECRETS + 8) {
            let secret = format!("redact-bound-{n:04}-xxxxxxxx");
            let one = hold_one(&secret);
            if redact(&secret).contains(&secret) {
                refused = Some(secret);
                drop(one);
                break;
            }
            held.push(one);
        }
        let secret = refused.expect("a secret past the bound");
        assert_eq!(secret_count(), MAX_SECRETS);
        assert!(refuse_hits(REDACT_SECRETS) > hits_before);
        assert!(ferroan_diag::render().contains("log.redact-secrets"));
        drop(held);
        assert_eq!(secret_count(), start);
        assert!(redact(&secret).contains(&secret));
    }

    #[test]
    fn an_oversized_line_is_omitted_without_copying_its_secret() {
        let _hold = test_secret_lock();
        register_secret("direct-secret-value");
        let before = truncate_hits(LOG_RECORD_BYTES);
        let huge = format!(
            "direct-secret-value password=hunter2{}",
            "q".repeat(MAX_RECORD_BYTES)
        );
        assert!(huge.len() > MAX_RECORD_BYTES);
        assert_eq!(redact(&huge), OMISSION);
        assert!(!redact(&huge).contains("direct-secret-value"));
        assert!(!redact(&huge).contains("hunter2"));
        assert!(truncate_hits(LOG_RECORD_BYTES) > before);
        let at_cap = "x".repeat(MAX_RECORD_BYTES);
        assert_eq!(redact(&at_cap), at_cap);
    }

    #[test]
    fn f021_redact_alloc() {
        let _hold = test_secret_lock();
        // The finding saved no input bytes. An empty line is that input.
        let input = "";
        assert!(input.is_empty());
        assert_eq!(redact(input), "");
    }

    #[test]
    fn f022_scrub_capabilities_alloc() {
        let input = "";
        assert!(input.is_empty());
        assert_eq!(
            scrub_capabilities(input, MAX_RECORD_BYTES),
            Ok(String::new())
        );
        assert_eq!(
            scrub_capabilities("see http://127.0.0.1/CAPS/abc/seed now", MAX_RECORD_BYTES),
            Ok("see [redacted-capability] now".to_owned())
        );
    }

    #[test]
    fn f023_scrub_queries_alloc() {
        let input = "";
        assert!(input.is_empty());
        assert_eq!(scrub_queries(input, MAX_RECORD_BYTES), Ok(String::new()));
        assert_eq!(
            scrub_queries("password=secret&x=1", MAX_RECORD_BYTES),
            Ok("password=[redacted]&x=1".to_owned())
        );
    }

    #[test]
    fn a_secret_replacement_that_would_pass_the_budget_is_omitted() {
        let _hold = test_secret_lock();
        let _lease = SessionSecrets::login(
            "expand-session-aaaaaaaa",
            "expand-secure-bbbbbbbb",
            123_456,
            "/CAPS/expand-secret-cccc/",
        );
        let unit = "123456";
        let count = MAX_RECORD_BYTES / unit.len();
        let line = unit.repeat(count);
        assert!(line.len() <= MAX_RECORD_BYTES);
        assert!(count * REPLACEMENT.len() > MAX_RECORD_BYTES);
        let before = truncate_hits(LOG_RECORD_BYTES);
        assert_eq!(redact(&line), OMISSION);
        assert!(!redact("code 123456").contains("123456"));
        assert!(truncate_hits(LOG_RECORD_BYTES) > before);
    }

    #[test]
    fn a_query_or_capability_scrub_that_would_pass_the_budget_is_omitted() {
        let _hold = test_secret_lock();
        // A value runs to `&` or whitespace, and a capability URL runs to
        // whitespace, so each copy is separated or the walk would see one span.
        let unit = "pass=x&";
        let count = MAX_RECORD_BYTES / unit.len();
        let line = unit.repeat(count);
        assert!(line.len() <= MAX_RECORD_BYTES);
        assert!(count * "pass=[redacted]&".len() > MAX_RECORD_BYTES);
        let before = truncate_hits(LOG_RECORD_BYTES);
        assert_eq!(redact(&line), OMISSION);
        assert_eq!(redact("pass=ab"), "pass=[redacted]");
        let caps = "http://a/CAPS/ ";
        let caps_count = MAX_RECORD_BYTES / caps.len();
        let caps_line = caps.repeat(caps_count);
        assert!(caps_line.len() <= MAX_RECORD_BYTES);
        assert!(caps_count * "[redacted-capability] ".len() > MAX_RECORD_BYTES);
        assert_eq!(redact(&caps_line), OMISSION);
        assert!(truncate_hits(LOG_RECORD_BYTES) > before);
        assert_eq!(
            redact("see http://a/CAPS/seed"),
            "see [redacted-capability]"
        );
    }

    fn hold_one(secret: &str) -> SessionSecrets {
        let mut secrets = SessionSecrets { held: Vec::new() };
        secrets.hold(secret, 8);
        secrets
    }

    fn truncate_hits(id: &str) -> u64 {
        let needle = format!("ferroan_limit_hits_total{{limit=\"{id}\",action=\"truncate\"}} ");
        ferroan_diag::metrics()
            .lines()
            .find_map(|line| line.strip_prefix(&needle))
            .and_then(|rest| rest.trim().parse().ok())
            .unwrap_or(0)
    }

    fn refuse_hits(id: &str) -> u64 {
        let needle = format!("ferroan_limit_hits_total{{limit=\"{id}\",action=\"refuse\"}} ");
        ferroan_diag::metrics()
            .lines()
            .find_map(|line| line.strip_prefix(&needle))
            .and_then(|rest| rest.trim().parse().ok())
            .unwrap_or(0)
    }
}

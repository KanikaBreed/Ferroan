// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The Phase 2 gate manifest.
//!
//! `cargo xtask live gate` prints every required scenario with its C# baseline,
//! its Ferroan result, and pass, skip, fail or pending. A required scenario
//! that is absent, skipped, pending, failed, or missing its baseline or its
//! observation fails the command. Skip is reserved for an explicitly optional
//! check. The command does not start a region.

use std::collections::BTreeMap;
use std::process::ExitCode;

/// Scenarios the gate table requires, in that table's order.
const REQUIRED: &[&str] = &[
    "login",
    "caps",
    "walk",
    "store-handoff",
    "prim-load",
    "object-properties",
    "prim-arrival",
    "animations",
    "avatars",
    "chat",
    "ferrobot",
    "build",
    "link",
    "inventory",
    "texture",
    "teleport",
    "hop",
    "neighbour",
    "child-view",
    "uploads",
    "object-cross",
    "parcel-timing",
    "parcel-properties",
    "parcel-empty",
    "parcel-multi",
    "parcel-lone",
    "parcel-legacy",
    "all",
    "report",
];

const MAX_ENTRIES: usize = 64;
const MAX_FIELD: usize = 256;
const MAX_BYTES: usize = 32 * 1024;

const SHIPPED: &str = include_str!("gate_manifest.txt");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Obligation {
    Required,
    Optional,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verdict {
    Pass,
    Skip,
    Fail,
    Pending,
}

impl Verdict {
    fn label(self) -> &'static str {
        match self {
            Verdict::Pass => "pass",
            Verdict::Skip => "skip",
            Verdict::Fail => "fail",
            Verdict::Pending => "pending",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Entry {
    name: String,
    obligation: Obligation,
    verdict: Verdict,
    baseline: String,
    observation: String,
}

#[derive(Debug)]
struct Failure {
    report: String,
    faults: String,
}

pub(crate) fn run() -> ExitCode {
    match evaluate(SHIPPED) {
        Ok(report) => {
            println!("{report}");
            ExitCode::SUCCESS
        }
        Err(failure) => {
            if !failure.report.is_empty() {
                println!("{}", failure.report);
            }
            eprintln!("live: {}", failure.faults);
            ExitCode::from(1)
        }
    }
}

/// A Ferroan [`Compare::Finish`](ferroan_bot::register::Compare) run whose child
/// observation is missing must not inherit the login compare.
pub(crate) fn ferroan_finish_without_observation(
    compare: ferroan_bot::register::Compare,
    ferroan: bool,
    has_child: bool,
) -> bool {
    ferroan && compare == ferroan_bot::register::Compare::Finish && !has_child
}

fn evaluate(text: &str) -> Result<String, Failure> {
    let entries = match parse(text) {
        Ok(entries) => entries,
        Err(faults) => {
            return Err(Failure {
                report: String::new(),
                faults,
            });
        }
    };
    let report = format_report(&entries);
    let faults = faults_of(&entries);
    if faults.is_empty() {
        Ok(report)
    } else {
        Err(Failure {
            report,
            faults: faults.join("\n"),
        })
    }
}

fn parse(text: &str) -> Result<Vec<Entry>, String> {
    if text.len() > MAX_BYTES {
        return Err(refuse(MAX_BYTES, text.len(), "gate manifest text"));
    }
    let mut entries = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if entries.len() == MAX_ENTRIES {
            return Err(refuse(
                MAX_ENTRIES,
                entries.len() + 1,
                "gate manifest entry",
            ));
        }
        entries.push(parse_line(index + 1, line)?);
    }
    Ok(entries)
}

fn parse_line(number: usize, line: &str) -> Result<Entry, String> {
    let fields = split_fields(number, line)?;
    let name = fields[0].clone();
    if !valid_name(&name) {
        return Err(format!(
            "manifest line {number}: the scenario name is invalid"
        ));
    }
    let obligation = match fields[1].as_str() {
        "required" => Obligation::Required,
        "optional" => Obligation::Optional,
        _ => {
            return Err(format!(
                "manifest line {number}: obligation is required or optional"
            ));
        }
    };
    let verdict = match fields[2].as_str() {
        "pass" => Verdict::Pass,
        "skip" => Verdict::Skip,
        "fail" => Verdict::Fail,
        "pending" => Verdict::Pending,
        _ => {
            return Err(format!(
                "manifest line {number}: verdict is pass, skip, fail or pending"
            ));
        }
    };
    Ok(Entry {
        name,
        obligation,
        verdict,
        baseline: empty_mark(&fields[3]),
        observation: empty_mark(&fields[4]),
    })
}

fn split_fields(number: usize, line: &str) -> Result<[String; 5], String> {
    let bytes = line.as_bytes();
    let mut index = 0;
    let mut fields = Vec::new();
    while index < bytes.len() {
        while index < bytes.len() && bytes[index] == b' ' {
            index += 1;
        }
        if index >= bytes.len() {
            break;
        }
        if fields.len() == 5 {
            return Err(format!("manifest line {number}: a line has an extra field"));
        }
        if bytes[index] == b'"' {
            let start = index + 1;
            let mut end = start;
            while end < bytes.len() && bytes[end] != b'"' {
                end += 1;
            }
            if end >= bytes.len() {
                return Err(format!("manifest line {number}: a quote is unclosed"));
            }
            let field = &line[start..end];
            bounded_field(field)?;
            fields.push(field.to_string());
            index = end + 1;
            if index < bytes.len() && bytes[index] != b' ' {
                return Err(format!(
                    "manifest line {number}: a closing quote must be followed by a space"
                ));
            }
        } else {
            let start = index;
            while index < bytes.len() && bytes[index] != b' ' {
                index += 1;
            }
            let field = &line[start..index];
            bounded_field(field)?;
            fields.push(field.to_string());
        }
    }
    if fields.len() != 5 {
        return Err(format!(
            "manifest line {number}: a line has five fields, found {}",
            fields.len()
        ));
    }
    Ok([
        fields[0].clone(),
        fields[1].clone(),
        fields[2].clone(),
        fields[3].clone(),
        fields[4].clone(),
    ])
}

fn bounded_field(field: &str) -> Result<(), String> {
    if field.len() > MAX_FIELD {
        return Err(refuse(MAX_FIELD, field.len(), "gate manifest field"));
    }
    Ok(())
}

fn refuse(configured: usize, observed: usize, route: &str) -> String {
    ferroan_diag::refuse(
        ferroan_diag::GATE_MANIFEST,
        ferroan_diag::Kind::Hard,
        configured as u64,
        observed as u64,
        route,
    );
    format!(
        "{route} exceeds {configured} (observed {observed}, limit {})",
        ferroan_diag::GATE_MANIFEST
    )
}

fn empty_mark(field: &str) -> String {
    if field == "-" {
        String::new()
    } else {
        field.to_string()
    }
}

fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) if first.is_ascii_alphanumeric() => {}
        _ => return false,
    }
    chars.all(|character| character.is_ascii_alphanumeric() || character == '-')
}

fn faults_of(entries: &[Entry]) -> Vec<String> {
    let mut faults = Vec::new();
    let mut by_name = BTreeMap::new();
    for entry in entries {
        if by_name.contains_key(&entry.name) {
            faults.push(format!("{}: duplicate", entry.name));
            continue;
        }
        by_name.insert(entry.name.clone(), entry);
    }
    for name in REQUIRED {
        match by_name.get(*name) {
            None => faults.push(format!("{name}: absent")),
            Some(entry) => faults.extend(required_faults(entry)),
        }
    }
    for entry in entries {
        if !REQUIRED.contains(&entry.name.as_str()) {
            faults.extend(extra_faults(entry));
        }
    }
    faults
}

fn required_faults(entry: &Entry) -> Vec<String> {
    let mut faults = Vec::new();
    if entry.obligation != Obligation::Required {
        faults.push(format!("{}: marked optional", entry.name));
        return faults;
    }
    match entry.verdict {
        Verdict::Skip => faults.push(format!("{}: skipped", entry.name)),
        Verdict::Pending => faults.push(format!("{}: pending", entry.name)),
        Verdict::Fail => faults.push(format!("{}: failed", entry.name)),
        Verdict::Pass => {}
    }
    if entry.baseline.is_empty() {
        faults.push(format!("{}: missing its baseline", entry.name));
    }
    if entry.observation.is_empty() {
        faults.push(format!("{}: missing its observation", entry.name));
    }
    faults
}

fn extra_faults(entry: &Entry) -> Vec<String> {
    let mut faults = Vec::new();
    if entry.obligation != Obligation::Optional {
        faults.push(format!("{}: not a gate scenario", entry.name));
        return faults;
    }
    match entry.verdict {
        Verdict::Skip => {}
        Verdict::Pending => faults.push(format!("{}: pending", entry.name)),
        Verdict::Fail => faults.push(format!("{}: failed", entry.name)),
        Verdict::Pass => {
            if entry.baseline.is_empty() {
                faults.push(format!("{}: missing its baseline", entry.name));
            }
            if entry.observation.is_empty() {
                faults.push(format!("{}: missing its observation", entry.name));
            }
        }
    }
    faults
}

fn format_report(entries: &[Entry]) -> String {
    let mut lines = Vec::new();
    for name in REQUIRED {
        match entries.iter().find(|entry| entry.name == *name) {
            Some(entry) => lines.push(format_entry(entry)),
            None => lines.push(format!("{name}\tbaseline=-\tferroan=-\tabsent")),
        }
    }
    for entry in entries {
        if !REQUIRED.contains(&entry.name.as_str()) {
            lines.push(format_entry(entry));
        }
    }
    lines.join("\n")
}

fn format_entry(entry: &Entry) -> String {
    format!(
        "{}\tbaseline={}\tferroan={}\t{}",
        entry.name,
        shown(&entry.baseline),
        shown(&entry.observation),
        entry.verdict.label()
    )
}

fn shown(value: &str) -> &str {
    if value.is_empty() { "-" } else { value }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn passing() -> String {
        let mut text = String::new();
        for name in REQUIRED {
            text.push_str(name);
            text.push_str(" required pass \"pin9-baseline\" \"second viewer saw it\"\n");
        }
        text
    }

    fn replace_login(text: &str, line: &str) -> String {
        text.replace(
            "login required pass \"pin9-baseline\" \"second viewer saw it\"",
            line,
        )
    }

    #[test]
    fn the_shipped_manifest_is_an_incomplete_run() {
        let failure = evaluate(SHIPPED).unwrap_err();
        assert!(
            failure.faults.contains("login: pending"),
            "{}",
            failure.faults
        );
        assert!(
            failure.faults.contains("build: pending"),
            "{}",
            failure.faults
        );
        assert!(
            failure.faults.contains("all: pending"),
            "{}",
            failure.faults
        );
        assert!(
            failure.faults.contains("link: pending"),
            "{}",
            failure.faults
        );
        assert!(
            failure.faults.contains("ferrobot: pending"),
            "{}",
            failure.faults
        );
        assert!(failure.report.contains("\tpending"), "{}", failure.report);
        assert!(!failure.report.contains("\tpass"), "{}", failure.report);
        let entries = parse(SHIPPED).unwrap();
        assert_eq!(entries.len(), REQUIRED.len());
        assert!(
            entries
                .iter()
                .all(|entry| entry.verdict == Verdict::Pending)
        );
        assert!(entries.iter().all(|entry| entry.observation.is_empty()));
        let ferrobot = entries
            .iter()
            .find(|entry| entry.name == "ferrobot")
            .unwrap();
        assert_eq!(ferrobot.obligation, Obligation::Required);
        assert_eq!(ferrobot.verdict, Verdict::Pending);
    }

    #[test]
    fn shipped_baselines_name_files_and_digests() {
        let root = crate::repo_root();
        let entries = parse(SHIPPED).unwrap();
        for entry in &entries {
            if entry.baseline.is_empty() {
                continue;
            }
            let path = entry.baseline.split(" | ").next().unwrap();
            let file = root.join(path);
            assert!(file.is_file(), "{}", file.display());
            if let Some(hex) = entry.baseline.split("sha256:").nth(1) {
                let hex = hex.split([' ', '|']).next().unwrap();
                let bytes = std::fs::read(&file).unwrap();
                assert_eq!(hex, sha256_hex(&bytes), "{path}");
            }
        }
    }

    #[test]
    fn registration_accepts_build_and_all_only() {
        use ferroan_bot::register::{Ferroan, get};
        assert!(matches!(get("build").unwrap().ferroan, Ferroan::Allow(24)));
        assert!(matches!(get("all").unwrap().ferroan, Ferroan::Allow(25)));
        assert!(matches!(
            get("store-handoff").unwrap().ferroan,
            Ferroan::Deny
        ));
        assert!(matches!(get("prim-load").unwrap().ferroan, Ferroan::Deny));
        assert!(matches!(
            get("parcel-empty").unwrap().ferroan,
            Ferroan::Deny
        ));
        assert!(matches!(
            get("object-cross").unwrap().ferroan,
            Ferroan::Deny
        ));
        assert!(get("link").is_none());
    }

    #[test]
    fn a_complete_manifest_passes_and_an_optional_skip_stays() {
        assert!(evaluate(&passing()).is_ok());
        let mut text = passing();
        text.push_str("sample-optional optional skip - -\n");
        let report = evaluate(&text).unwrap();
        assert!(report.contains("sample-optional\tbaseline=-\tferroan=-\tskip"));
    }

    #[test]
    fn removing_an_entry_fails() {
        let text = passing()
            .lines()
            .filter(|line| !line.starts_with("login "))
            .collect::<Vec<_>>()
            .join("\n");
        let failure = evaluate(&text).unwrap_err();
        assert!(
            failure.faults.contains("login: absent"),
            "{}",
            failure.faults
        );
        assert!(
            failure
                .report
                .contains("login\tbaseline=-\tferroan=-\tabsent")
        );
    }

    #[test]
    fn a_required_skip_fails() {
        let failure = evaluate(&replace_login(&passing(), "login required skip - -")).unwrap_err();
        assert!(
            failure.faults.contains("login: skipped"),
            "{}",
            failure.faults
        );
    }

    #[test]
    fn a_pass_line_with_no_observation_fails() {
        let failure = evaluate(&replace_login(
            &passing(),
            "login required pass \"pin9-baseline\" -",
        ))
        .unwrap_err();
        assert!(
            failure.faults.contains("login: missing its observation"),
            "{}",
            failure.faults
        );
        assert!(
            failure
                .report
                .contains("login\tbaseline=pin9-baseline\tferroan=-\tpass")
        );
    }

    #[test]
    fn a_pending_required_scenario_fails() {
        let failure = evaluate(&replace_login(
            &passing(),
            "login required pending \"pin9-baseline\" \"second viewer saw it\"",
        ))
        .unwrap_err();
        assert!(
            failure.faults.contains("login: pending"),
            "{}",
            failure.faults
        );
    }

    #[test]
    fn a_failed_required_scenario_fails() {
        let failure = evaluate(&replace_login(
            &passing(),
            "login required fail \"pin9-baseline\" \"second viewer saw it\"",
        ))
        .unwrap_err();
        assert!(
            failure.faults.contains("login: failed"),
            "{}",
            failure.faults
        );
    }

    #[test]
    fn a_pass_without_a_baseline_fails() {
        let failure = evaluate(&replace_login(
            &passing(),
            "login required pass - \"second viewer saw it\"",
        ))
        .unwrap_err();
        assert!(
            failure.faults.contains("login: missing its baseline"),
            "{}",
            failure.faults
        );
    }

    #[test]
    fn marking_a_required_scenario_optional_fails() {
        let failure = evaluate(&replace_login(&passing(), "login optional skip - -")).unwrap_err();
        assert!(
            failure.faults.contains("login: marked optional"),
            "{}",
            failure.faults
        );
    }

    #[test]
    fn an_unknown_required_name_fails_and_an_optional_one_may_skip() {
        let mut extra = passing();
        extra.push_str("rider required pass \"pin9-baseline\" \"second viewer saw it\"\n");
        let failure = evaluate(&extra).unwrap_err();
        assert!(
            failure.faults.contains("rider: not a gate scenario"),
            "{}",
            failure.faults
        );
        assert!(!REQUIRED.contains(&"rider"));
    }

    #[test]
    fn optional_pending_and_fail_do_not_pass() {
        let mut pending = passing();
        pending.push_str("sample-optional optional pending - -\n");
        let failure = evaluate(&pending).unwrap_err();
        assert!(
            failure.faults.contains("sample-optional: pending"),
            "{}",
            failure.faults
        );
        let mut failed = passing();
        failed.push_str("sample-optional optional fail \"pin9-baseline\" \"saw it\"\n");
        let failure = evaluate(&failed).unwrap_err();
        assert!(
            failure.faults.contains("sample-optional: failed"),
            "{}",
            failure.faults
        );
    }

    #[test]
    fn a_duplicate_name_fails() {
        let mut text = passing();
        text.push_str("login required pass \"pin9-baseline\" \"second viewer saw it\"\n");
        let failure = evaluate(&text).unwrap_err();
        assert!(
            failure.faults.contains("login: duplicate"),
            "{}",
            failure.faults
        );
    }

    #[test]
    fn an_oversized_manifest_is_refused() {
        let text = "x".repeat(MAX_BYTES + 1);
        let failure = evaluate(&text).unwrap_err();
        assert!(
            failure.faults.contains("gate.manifest"),
            "{}",
            failure.faults
        );
        assert!(failure.report.is_empty());
    }

    #[test]
    fn too_many_entries_are_refused() {
        let mut text = String::new();
        for index in 0..=MAX_ENTRIES {
            text.push_str(&format!("extra{index} optional skip - -\n"));
        }
        let failure = evaluate(&text).unwrap_err();
        assert!(
            failure.faults.contains("gate.manifest"),
            "{}",
            failure.faults
        );
        assert!(failure.report.is_empty());
    }

    #[test]
    fn a_long_field_is_refused() {
        let field = "y".repeat(MAX_FIELD + 1);
        let text = format!("login required pass \"{field}\" \"second viewer saw it\"\n");
        let failure = evaluate(&text).unwrap_err();
        assert!(
            failure.faults.contains("gate.manifest"),
            "{}",
            failure.faults
        );
    }

    #[test]
    fn a_ferroan_finish_without_a_child_observation_is_not_a_login_pass() {
        use ferroan_bot::register::Compare;
        assert!(ferroan_finish_without_observation(
            Compare::Finish,
            true,
            false
        ));
        assert!(!ferroan_finish_without_observation(
            Compare::Finish,
            true,
            true
        ));
        assert!(!ferroan_finish_without_observation(
            Compare::Finish,
            false,
            false
        ));
        assert!(!ferroan_finish_without_observation(
            Compare::Login,
            true,
            false
        ));
        assert!(!ferroan_finish_without_observation(
            Compare::Region,
            true,
            false
        ));
    }

    fn sha256_hex(bytes: &[u8]) -> String {
        use sha2::{Digest, Sha256};
        let digest = Sha256::digest(bytes);
        let mut hex = String::with_capacity(digest.len() * 2);
        for byte in digest {
            hex.push_str(&format!("{byte:02x}"));
        }
        hex
    }
}

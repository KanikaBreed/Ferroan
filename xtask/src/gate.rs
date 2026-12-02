// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The Phase 2 gate manifest.
//!
//! `cargo xtask live gate` prints every required obligation with its C# baseline,
//! its Ferroan result, and pass, skip, fail or pending. A required obligation
//! that is absent, skipped, pending, failed, or missing its baseline or its
//! observation fails the command. A pass or a fail reports the shipped baseline
//! for that row, `xtask/src/gate_baselines/<name>.txt`, even when the submitted
//! citation names another file or omits the fixture or the digest. It is the
//! measured value in the
//! C# evidence and the Ferroan evidence for that obligation and side, and those
//! values must agree. An archive row records the cache mode as metadata and
//! compares the restored asset separately. Skip is reserved for an explicitly
//! optional check. The command does not start a region.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::Read;
use std::path::{Component, Path};
use std::process::ExitCode;

struct Row {
    name: &'static str,
    members: &'static [&'static str],
    children: &'static [&'static str],
}

/// An optional line is not a gate-table row. It has no members or children.
const EXTRA: Row = Row {
    name: "extra",
    members: &[],
    children: &[],
};

/// Obligations the gate table requires, in that table's order.
const ROWS: &[Row] = &[
    Row {
        name: "login",
        members: &["login"],
        children: &[],
    },
    Row {
        name: "caps",
        members: &["seed", "empty-poll"],
        children: &[],
    },
    Row {
        name: "walk",
        members: &["walk"],
        children: &[],
    },
    Row {
        name: "store-handoff",
        members: &["store-handoff"],
        children: &[],
    },
    Row {
        name: "prim-load",
        members: &["prim-load"],
        children: &[],
    },
    Row {
        name: "object-properties",
        members: &["object-properties"],
        children: &[],
    },
    Row {
        name: "compressed-update",
        members: &["packet-bodies", "pending-zeros"],
        children: &[],
    },
    Row {
        name: "prim-arrival",
        members: &["prim-arrival"],
        children: &[],
    },
    Row {
        name: "arrival-probes",
        members: &["arrival-probes"],
        children: &[],
    },
    Row {
        name: "cache-selection",
        members: &[
            "selected",
            "recent-edit",
            "eligibility-window",
            "excluded",
            "cache-miss",
            "distance-reentry",
            "pseudo-crc",
        ],
        children: &[],
    },
    Row {
        name: "animations",
        members: &["animations"],
        children: &[],
    },
    Row {
        name: "avatars",
        members: &["avatars"],
        children: &[],
    },
    Row {
        name: "see-avs",
        members: &["hide", "reappear", "suppression"],
        children: &[],
    },
    Row {
        name: "chat",
        members: &["chat"],
        children: &[],
    },
    Row {
        name: "ferrobot",
        members: &["ferrobot"],
        children: &[],
    },
    Row {
        name: "build",
        members: &["scale", "rename", "move", "rotate", "texture", "kill"],
        children: &[],
    },
    Row {
        name: "link",
        members: &["link", "unlink", "duplicate"],
        children: &[],
    },
    Row {
        name: "non-owner-denial",
        members: &[
            "denied-edit",
            "inventory-result",
            "unchanged-source",
            "denied-alert",
            "owner-success",
        ],
        children: &[],
    },
    Row {
        name: "store-swap",
        members: &["sqlite", "mysql", "pgsql"],
        children: &[],
    },
    Row {
        name: "backup-periodic",
        members: &["backup-periodic"],
        children: &[],
    },
    Row {
        name: "backup-forced",
        members: &["backup-forced"],
        children: &[],
    },
    Row {
        name: "store-reopen",
        members: &["sqlite", "mysql", "pgsql"],
        children: &[],
    },
    Row {
        name: "inventory",
        members: &["window", "take", "delete", "rez-csharp", "rez-ferroan"],
        children: &[],
    },
    Row {
        name: "texture",
        members: &["texture"],
        children: &[],
    },
    Row {
        name: "uploads",
        members: &["unbaked", "upload-replies", "cached-asset", "baked-relog"],
        children: &[],
    },
    Row {
        name: "teleport",
        members: &["teleport"],
        children: &[],
    },
    Row {
        name: "hop",
        members: &["hop"],
        children: &[],
    },
    Row {
        name: "neighbour",
        members: &["neighbour"],
        children: &[],
    },
    Row {
        name: "child-seed",
        members: &["child-seed"],
        children: &[],
    },
    Row {
        name: "child-view",
        members: &["child-view"],
        children: &[],
    },
    Row {
        name: "agent-position",
        members: &["agent-position"],
        children: &[],
    },
    Row {
        name: "child-throttle",
        members: &["child-throttle"],
        children: &[],
    },
    Row {
        name: "object-cross",
        members: &["eastbound", "reverse", "refusal"],
        children: &[],
    },
    Row {
        name: "parcel-timing",
        members: &["parcel-timing"],
        children: &[],
    },
    Row {
        name: "parcel-properties",
        members: &["parcel-properties"],
        children: &[],
    },
    Row {
        name: "parcel-empty",
        members: &["parcel-empty"],
        children: &[],
    },
    Row {
        name: "parcel-multi",
        members: &["parcel-multi"],
        children: &[],
    },
    Row {
        name: "parcel-lone",
        members: &["parcel-lone"],
        children: &[],
    },
    Row {
        name: "parcel-legacy",
        members: &["parcel-legacy"],
        children: &[],
    },
    Row {
        name: "oar-replace",
        members: &[
            "settings-handshake",
            "telehub-save",
            "terrain-rows",
            "about-land",
            "restart",
            "loaded-asset",
        ],
        children: &[],
    },
    Row {
        name: "oar-merge",
        members: &[
            "survivors",
            "terrain-rows",
            "about-land",
            "restart",
            "loaded-asset",
        ],
        children: &[],
    },
    Row {
        name: "edit-dispose-restart",
        members: &["edit", "dispose", "backup", "restart"],
        children: &[],
    },
    Row {
        name: "cross-backend-reopen",
        members: &["source", "destination"],
        children: &[],
    },
    Row {
        name: "all",
        members: &[],
        children: &[
            "login",
            "walk",
            "chat",
            "build",
            "teleport",
            "texture",
            "inventory",
            "neighbour",
        ],
    },
    Row {
        name: "report",
        members: &[],
        children: &[],
    },
];

const MAX_ENTRIES: usize = 64;
const MAX_FIELD: usize = 256;
const MAX_BYTES: usize = 32 * 1024;
const MAX_EVIDENCE: usize = 16 * 1024;
const MAX_RECORDS: usize = 64;
const MAX_FIXTURE: usize = 64 * 1024;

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

struct Citation {
    pin9: Vec<String>,
    scenario: String,
    observe: String,
    members: Vec<String>,
    children: Vec<String>,
    fixture: String,
    sha256: String,
    /// Members whose evidence must name the restored asset, separate from any
    /// capture mode.
    assets: Vec<String>,
    /// `(member, allowed capture mode)` pairs. The mode is metadata. It is not
    /// the measured asset.
    modes: Vec<(String, String)>,
}

struct Record {
    scenario: String,
    side: String,
    member: String,
    child: String,
    outcome: String,
    literal: String,
    /// Capture mode for this member. Empty when the citation names none.
    mode: String,
    /// Restored asset id and the digest of the fetched bytes.
    asset: String,
}

struct Index {
    scenario: String,
    csharp: String,
    ferroan: String,
    fixture: String,
    sha256: String,
}

pub(crate) fn run() -> ExitCode {
    match evaluate(SHIPPED, &crate::repo_root()) {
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
/// observation is missing must not inherit the login compare. The live caller
/// is Linux-only; the unit tests keep the predicate on every host.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn ferroan_finish_without_observation(
    compare: ferroan_bot::register::Compare,
    ferroan: bool,
    has_child: bool,
) -> bool {
    ferroan && compare == ferroan_bot::register::Compare::Finish && !has_child
}

fn evaluate(text: &str, root: &Path) -> Result<String, Failure> {
    let entries = match parse(text) {
        Ok(entries) => entries,
        Err(faults) => {
            return Err(Failure {
                report: String::new(),
                faults,
            });
        }
    };
    let mut faults = Vec::new();
    let mut by_name: BTreeMap<&str, &Entry> = BTreeMap::new();
    for entry in &entries {
        if by_name.contains_key(entry.name.as_str()) {
            faults.push(format!("{}: duplicate", entry.name));
            continue;
        }
        by_name.insert(entry.name.as_str(), entry);
    }
    let mut lines = Vec::new();
    for row in ROWS {
        match by_name.get(row.name) {
            None => {
                faults.push(format!("{}: absent", row.name));
                lines.push(format!("{}\tbaseline=-\tferroan=-\tabsent", row.name));
            }
            Some(entry) => {
                let (line, more) = judge_required(entry, row, root);
                lines.push(line);
                faults.extend(more);
            }
        }
    }
    for entry in &entries {
        if !is_required(&entry.name) {
            let (line, more) = judge_extra(entry, root);
            lines.push(line);
            faults.extend(more);
        }
    }
    let report = lines.join("\n");
    if faults.is_empty() {
        Ok(report)
    } else {
        Err(Failure {
            report,
            faults: faults.join("\n"),
        })
    }
}

fn is_required(name: &str) -> bool {
    ROWS.iter().any(|row| row.name == name)
}

fn is_aggregate(row: &Row) -> bool {
    row.name == "report" || !row.children.is_empty()
}

fn expected_children(row: &Row) -> Vec<&'static str> {
    if row.name == "report" {
        ROWS.iter()
            .filter(|other| other.name != "report")
            .map(|other| other.name)
            .collect()
    } else {
        row.children.to_vec()
    }
}

fn judge_required(entry: &Entry, row: &Row, root: &Path) -> (String, Vec<String>) {
    if entry.obligation != Obligation::Required {
        return (
            format_line(entry, entry.verdict),
            vec![format!("{}: marked optional", entry.name)],
        );
    }
    let (shown, faults) = judge_verdict(entry, row, root);
    (format_line(entry, shown), faults)
}

fn judge_extra(entry: &Entry, root: &Path) -> (String, Vec<String>) {
    if entry.obligation != Obligation::Optional {
        return (
            format_line(entry, entry.verdict),
            vec![format!("{}: not a gate scenario", entry.name)],
        );
    }
    match entry.verdict {
        Verdict::Skip => (format_line(entry, Verdict::Skip), Vec::new()),
        Verdict::Pending => (
            format_line(entry, Verdict::Pending),
            vec![format!("{}: pending", entry.name)],
        ),
        Verdict::Pass | Verdict::Fail => {
            let (shown, faults) = judge_verdict(entry, &EXTRA, root);
            (format_line(entry, shown), faults)
        }
    }
}

fn judge_verdict(entry: &Entry, row: &Row, root: &Path) -> (Verdict, Vec<String>) {
    match entry.verdict {
        Verdict::Skip => {
            let mut faults = vec![format!("{}: skipped", entry.name)];
            faults.extend(empty_field_faults(entry));
            (Verdict::Skip, faults)
        }
        Verdict::Pending => {
            let mut faults = citation_faults(entry, row, root);
            faults.push(format!("{}: pending", entry.name));
            if entry.observation.is_empty() {
                faults.push(format!("{}: missing its observation", entry.name));
            }
            (Verdict::Pending, faults)
        }
        Verdict::Pass | Verdict::Fail => evidence_verdict(entry, row, root),
    }
}

fn empty_field_faults(entry: &Entry) -> Vec<String> {
    let mut faults = Vec::new();
    if entry.baseline.is_empty() {
        faults.push(format!("{}: missing its baseline", entry.name));
    }
    if entry.observation.is_empty() {
        faults.push(format!("{}: missing its observation", entry.name));
    }
    faults
}

fn citation_faults(entry: &Entry, row: &Row, root: &Path) -> Vec<String> {
    if entry.baseline.is_empty() {
        return vec![format!("{}: missing its baseline", entry.name)];
    }
    let text = match read_named(root, &entry.baseline, &entry.name, "baseline") {
        Ok(text) => text,
        Err(fault) => return vec![fault],
    };
    let citation = match parse_citation(&text) {
        Ok(citation) => citation,
        Err(fault) => return vec![format!("{}: {fault}", entry.name)],
    };
    let mut faults = Vec::new();
    if citation.scenario != entry.name {
        faults.push(if citation.scenario.is_empty() {
            format!("{}: baseline does not name its scenario", entry.name)
        } else {
            format!("{}: baseline is for {}", entry.name, citation.scenario)
        });
    }
    if citation.observe.is_empty() {
        faults.push(format!(
            "{}: baseline does not name the observation",
            entry.name
        ));
    }
    if is_aggregate(row) {
        faults.extend(set_faults(
            &entry.name,
            "child",
            &expected_children(row),
            &citation.children,
        ));
    } else {
        if citation.pin9.is_empty() || citation.pin9.iter().any(|pin| !valid_pin9(pin)) {
            faults.push(format!(
                "{}: baseline does not name its pin9 comparator",
                entry.name
            ));
        }
        faults.extend(set_faults(
            &entry.name,
            "member",
            row.members,
            &citation.members,
        ));
    }
    match load_shipped(root, &entry.name) {
        Ok(shipped) => faults.extend(fixture_faults(entry, root, &shipped)),
        Err(fault) => faults.push(fault),
    }
    faults
}

fn shipped_baseline_path(name: &str) -> String {
    format!("xtask/src/gate_baselines/{name}.txt")
}

fn load_shipped(root: &Path, name: &str) -> Result<Citation, String> {
    let text = read_named(root, &shipped_baseline_path(name), name, "shipped baseline")?;
    parse_citation(&text).map_err(|fault| format!("{name}: {fault}"))
}

fn evidence_verdict(entry: &Entry, row: &Row, root: &Path) -> (Verdict, Vec<String>) {
    let faults = empty_field_faults(entry);
    if !faults.is_empty() {
        return (unconfirmed(entry.verdict), faults);
    }
    if row.name == EXTRA.name {
        return unbound_verdict(entry, row, root);
    }
    bound_verdict(entry, row, root)
}

fn unbound_verdict(entry: &Entry, row: &Row, root: &Path) -> (Verdict, Vec<String>) {
    let mut faults = Vec::new();
    let baseline = read_records(root, &entry.baseline, &entry.name, "baseline", "csharp");
    let observation = read_records(
        root,
        &entry.observation,
        &entry.name,
        "observation",
        "ferroan",
    );
    let (baseline, observation) = match (baseline, observation) {
        (Ok(baseline), Ok(observation)) => (baseline, observation),
        (baseline, observation) => {
            if let Err(fault) = baseline {
                faults.push(fault);
            }
            if let Err(fault) = observation {
                faults.push(fault);
            }
            return (unconfirmed(entry.verdict), faults);
        }
    };
    let kind = if is_aggregate(row) { "child" } else { "member" };
    let expected = if is_aggregate(row) {
        expected_children(row)
    } else if row.members.is_empty() {
        // An optional extra has no fixed members. One pass record is enough.
        Vec::new()
    } else {
        row.members.to_vec()
    };
    if expected.is_empty() {
        faults.extend(identity_faults(
            &entry.name,
            "baseline",
            "csharp",
            &baseline,
        ));
        faults.extend(identity_faults(
            &entry.name,
            "observation",
            "ferroan",
            &observation,
        ));
    } else {
        faults.extend(set_faults(
            &entry.name,
            kind,
            &expected,
            &keys_of(&baseline, kind),
        ));
        faults.extend(set_faults(
            &entry.name,
            kind,
            &expected,
            &keys_of(&observation, kind),
        ));
        faults.extend(identity_faults(
            &entry.name,
            "baseline",
            "csharp",
            &baseline,
        ));
        faults.extend(identity_faults(
            &entry.name,
            "observation",
            "ferroan",
            &observation,
        ));
    }
    let derived = derive(&baseline, &observation, &expected);
    finish_verdict(entry, derived, faults)
}

fn bound_verdict(entry: &Entry, row: &Row, root: &Path) -> (Verdict, Vec<String>) {
    let mut faults = citation_faults(entry, row, root);
    let shipped = load_shipped(root, &entry.name).ok();
    let index = match read_index(root, &entry.observation, &entry.name) {
        Ok(index) => index,
        Err(fault) => {
            faults.push(fault);
            return (unconfirmed(entry.verdict), faults);
        }
    };
    if let Some(shipped) = &shipped {
        faults.extend(tie_faults(&entry.name, shipped, &index));
    }
    let baseline = read_records(root, &index.csharp, &entry.name, "baseline", "csharp");
    let observation = read_records(root, &index.ferroan, &entry.name, "observation", "ferroan");
    let (baseline, observation) = match (baseline, observation) {
        (Ok(baseline), Ok(observation)) => (baseline, observation),
        (baseline, observation) => {
            if let Err(fault) = baseline {
                faults.push(fault);
            }
            if let Err(fault) = observation {
                faults.push(fault);
            }
            return (unconfirmed(entry.verdict), faults);
        }
    };
    let kind = if is_aggregate(row) { "child" } else { "member" };
    let expected = if is_aggregate(row) {
        expected_children(row)
    } else {
        row.members.to_vec()
    };
    faults.extend(set_faults(
        &entry.name,
        kind,
        &expected,
        &keys_of(&baseline, kind),
    ));
    faults.extend(set_faults(
        &entry.name,
        kind,
        &expected,
        &keys_of(&observation, kind),
    ));
    faults.extend(identity_faults(
        &entry.name,
        "baseline",
        "csharp",
        &baseline,
    ));
    faults.extend(identity_faults(
        &entry.name,
        "observation",
        "ferroan",
        &observation,
    ));
    let measured = measure_faults(
        &entry.name,
        &expected,
        &baseline,
        &observation,
        shipped.as_ref(),
    );
    let derived = if measured.is_empty() {
        derive(&baseline, &observation, &expected)
    } else {
        faults.extend(measured);
        Some(Verdict::Fail)
    };
    finish_verdict(entry, derived, faults)
}

fn finish_verdict(
    entry: &Entry,
    derived: Option<Verdict>,
    mut faults: Vec<String>,
) -> (Verdict, Vec<String>) {
    match (entry.verdict, derived) {
        (_, Some(Verdict::Fail)) => faults.push(format!("{}: failed", entry.name)),
        (Verdict::Fail, Some(Verdict::Pass)) => faults.push(format!(
            "{}: verdict does not match its evidence",
            entry.name
        )),
        _ => {}
    }
    let shown = if matches!(derived, Some(Verdict::Pass)) && faults.is_empty() {
        Verdict::Pass
    } else {
        unconfirmed(entry.verdict)
    };
    (shown, faults)
}

fn read_index(root: &Path, field: &str, name: &str) -> Result<Index, String> {
    let text = read_named(root, field, name, "observation")?;
    parse_index(&text).map_err(|fault| format!("{name}: observation is not a comparison ({fault})"))
}

fn parse_index(text: &str) -> Result<Index, String> {
    let mut index = Index {
        scenario: String::new(),
        csharp: String::new(),
        ferroan: String::new(),
        fixture: String::new(),
        sha256: String::new(),
    };
    let mut count = 0;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        count += 1;
        if count > MAX_RECORDS {
            return Err(refuse(MAX_RECORDS, count, "gate evidence record"));
        }
        let Some((key, value)) = split_key(line) else {
            return Err("unknown field".to_string());
        };
        if value.is_empty() {
            return Err("empty field".to_string());
        }
        match key {
            "scenario" => index.scenario = value.to_string(),
            "csharp" => index.csharp = value.to_string(),
            "ferroan" => index.ferroan = value.to_string(),
            "fixture" => index.fixture = value.to_string(),
            "sha256" => index.sha256 = value.to_string(),
            _ => return Err("unknown field".to_string()),
        }
    }
    if index.scenario.is_empty() || !relative_path(&index.csharp) || !relative_path(&index.ferroan)
    {
        return Err("incomplete comparison".to_string());
    }
    if !index.fixture.is_empty() && !relative_path(&index.fixture) {
        return Err("incomplete comparison".to_string());
    }
    Ok(index)
}

fn tie_faults(name: &str, citation: &Citation, index: &Index) -> Vec<String> {
    let fixture_ok = citation.fixture.is_empty() || index.fixture == citation.fixture;
    let digest_ok =
        citation.sha256.is_empty() || index.sha256.eq_ignore_ascii_case(&citation.sha256);
    if index.scenario == name && fixture_ok && digest_ok {
        Vec::new()
    } else if !fixture_ok || !digest_ok {
        vec![format!("{name}: observation is not tied to its baseline")]
    } else {
        vec![format!(
            "{name}: observation is not a comparison for {name}"
        )]
    }
}

fn measure_faults(
    name: &str,
    expected: &[&str],
    baseline: &[Record],
    observation: &[Record],
    citation: Option<&Citation>,
) -> Vec<String> {
    let mut faults = Vec::new();
    for key in expected {
        let Some(left) = literal_for(baseline, key) else {
            continue;
        };
        let Some(right) = literal_for(observation, key) else {
            continue;
        };
        if left != right {
            faults.push(format!("{name}: measured value differs for {key}"));
            continue;
        }
        if left == *key {
            faults.push(format!("{name}: measured value is only its label"));
            continue;
        }
        let Some(citation) = citation else {
            continue;
        };
        let allowed: Vec<&str> = citation
            .modes
            .iter()
            .filter(|(member, _)| member == key)
            .map(|(_, value)| value.as_str())
            .collect();
        if !allowed.is_empty() {
            let left_mode = record_field(baseline, key, |record| record.mode.as_str());
            let right_mode = record_field(observation, key, |record| record.mode.as_str());
            if !matches!(
                (left_mode, right_mode),
                (Some(left_mode), Some(right_mode))
                    if allowed.contains(&left_mode) && allowed.contains(&right_mode)
            ) {
                faults.push(format!("{name}: capture mode is absent for {key}"));
            }
        }
        if citation.assets.iter().any(|member| member == key) {
            let left_asset = record_field(baseline, key, |record| record.asset.as_str());
            let right_asset = record_field(observation, key, |record| record.asset.as_str());
            match (left_asset, right_asset) {
                (Some(left_asset), Some(right_asset))
                    if left_asset == right_asset && asset_result(left_asset) => {}
                (Some(left_asset), Some(right_asset)) if left_asset != right_asset => {
                    faults.push(format!("{name}: measured asset differs for {key}"));
                }
                _ => faults.push(format!("{name}: measured asset is absent for {key}")),
            }
        }
    }
    faults
}

fn record_field<'a>(
    records: &'a [Record],
    name: &str,
    field: impl Fn(&'a Record) -> &'a str,
) -> Option<&'a str> {
    let mut found = None;
    for record in records {
        let key = if record.child.is_empty() {
            record.member.as_str()
        } else {
            record.child.as_str()
        };
        if key != name {
            continue;
        }
        let value = field(record);
        if value.is_empty() {
            continue;
        }
        if found.is_some() {
            return None;
        }
        found = Some(value);
    }
    found
}

fn asset_result(value: &str) -> bool {
    let mut parts = value.split(' ');
    let Some(id) = parts.next() else {
        return false;
    };
    let Some(digest) = parts.next() else {
        return false;
    };
    parts.next().is_none() && valid_uuid(id) && valid_hex(digest)
}

fn valid_uuid(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    for (index, byte) in bytes.iter().enumerate() {
        let hyphen = index == 8 || index == 13 || index == 18 || index == 23;
        if hyphen {
            if *byte != b'-' {
                return false;
            }
        } else if !byte.is_ascii_hexdigit() {
            return false;
        }
    }
    true
}

fn literal_for<'a>(records: &'a [Record], name: &str) -> Option<&'a str> {
    let mut found = None;
    for record in records {
        let key = if record.child.is_empty() {
            record.member.as_str()
        } else {
            record.child.as_str()
        };
        if key == name {
            if found.is_some() {
                return None;
            }
            found = Some(record.literal.as_str());
        }
    }
    found
}

fn unconfirmed(declared: Verdict) -> Verdict {
    if declared == Verdict::Pass {
        Verdict::Fail
    } else {
        declared
    }
}

fn derive(baseline: &[Record], observation: &[Record], expected: &[&str]) -> Option<Verdict> {
    if expected.is_empty() {
        return one_outcome(baseline).and_then(|left| {
            one_outcome(observation).map(|right| {
                if left == "fail" || right == "fail" {
                    Verdict::Fail
                } else {
                    Verdict::Pass
                }
            })
        });
    }
    let mut failed = false;
    for name in expected {
        let left = outcome_for(baseline, name)?;
        let right = outcome_for(observation, name)?;
        if left == "fail" || right == "fail" {
            failed = true;
        }
    }
    Some(if failed { Verdict::Fail } else { Verdict::Pass })
}

fn one_outcome(records: &[Record]) -> Option<&str> {
    let first = records.first()?;
    if records.len() == 1 {
        Some(first.outcome.as_str())
    } else {
        None
    }
}

fn outcome_for<'a>(records: &'a [Record], name: &str) -> Option<&'a str> {
    let mut found = None;
    for record in records {
        let key = if record.child.is_empty() {
            record.member.as_str()
        } else {
            record.child.as_str()
        };
        if key == name {
            if found.is_some() {
                return None;
            }
            found = Some(record.outcome.as_str());
        }
    }
    found
}

fn keys_of(records: &[Record], kind: &str) -> Vec<String> {
    records
        .iter()
        .map(|record| {
            if kind == "child" {
                record.child.clone()
            } else {
                record.member.clone()
            }
        })
        .filter(|key| !key.is_empty())
        .collect()
}

fn identity_faults(name: &str, field: &str, side: &str, records: &[Record]) -> Vec<String> {
    let mut faults = Vec::new();
    for record in records {
        if record.scenario != name || record.side != side {
            faults.push(format!("{name}: {field} is not a {side} {name} result"));
            break;
        }
    }
    faults
}

fn set_faults(name: &str, kind: &str, expected: &[&str], present: &[String]) -> Vec<String> {
    let mut faults = Vec::new();
    let mut seen = Vec::new();
    for item in present {
        if seen.iter().any(|previous: &String| previous == item) {
            faults.push(format!("{name}: duplicate {kind} {item}"));
        } else {
            seen.push(item.clone());
        }
        if !expected.iter().any(|wanted| wanted == item) {
            faults.push(format!("{name}: unexpected {kind} {item}"));
        }
    }
    for wanted in expected {
        if !present.iter().any(|item| item == wanted) {
            faults.push(format!("{name}: missing {kind} {wanted}"));
        }
    }
    faults
}

fn fixture_faults(entry: &Entry, root: &Path, citation: &Citation) -> Vec<String> {
    if citation.fixture.is_empty() && citation.sha256.is_empty() {
        return Vec::new();
    }
    if citation.fixture.is_empty() || !relative_path(&citation.fixture) {
        return vec![format!("{}: baseline fixture is absent", entry.name)];
    }
    let path = root.join(&citation.fixture);
    let length = match std::fs::metadata(&path).map(|meta| meta.len()) {
        Ok(length) => length,
        Err(_) => return vec![format!("{}: baseline fixture is absent", entry.name)],
    };
    if length > MAX_FIXTURE as u64 {
        return vec![refuse(MAX_FIXTURE, length as usize, "gate fixture")];
    }
    if citation.sha256.is_empty() {
        return Vec::new();
    }
    if !valid_hex(&citation.sha256) {
        return vec![format!("{}: baseline digest is invalid", entry.name)];
    }
    match sha256_file(&path) {
        Ok(digest) if digest.eq_ignore_ascii_case(&citation.sha256) => Vec::new(),
        Ok(_) => vec![format!("{}: baseline digest does not match", entry.name)],
        Err(message) => vec![format!("{}: {message}", entry.name)],
    }
}

fn read_records(
    root: &Path,
    field: &str,
    name: &str,
    which: &str,
    side: &str,
) -> Result<Vec<Record>, String> {
    let text = read_named(root, field, name, which)?;
    match parse_evidence(&text) {
        Ok(records) if records.iter().all(|record| record.side == side) => Ok(records),
        Ok(_) => Err(format!("{name}: {which} is not a {side} {name} result")),
        Err(fault) => Err(format!(
            "{name}: {which} is not a {side} {name} result ({fault})"
        )),
    }
}

fn read_named(root: &Path, field: &str, name: &str, which: &str) -> Result<String, String> {
    if !relative_path(field) {
        return Err(format!("{name}: {which} is absent"));
    }
    let path = root.join(field);
    match read_bounded(&path) {
        Ok(text) => Ok(text),
        Err(message) if message == "absent" => Err(format!("{name}: {which} is absent")),
        Err(message) => Err(format!("{name}: {message}")),
    }
}

fn read_bounded(path: &Path) -> Result<String, String> {
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(_) => return Err("absent".to_string()),
    };
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let read = match file.read(&mut chunk) {
            Ok(read) => read,
            Err(error) => return Err(format!("unreadable ({error})")),
        };
        if read == 0 {
            break;
        }
        if bytes.len() + read > MAX_EVIDENCE {
            return Err(refuse(
                MAX_EVIDENCE,
                bytes.len() + read,
                "gate evidence file",
            ));
        }
        bytes.extend_from_slice(&chunk[..read]);
    }
    String::from_utf8(bytes).map_err(|_| "evidence is not utf-8".to_string())
}

fn parse_citation(text: &str) -> Result<Citation, String> {
    let mut citation = Citation {
        pin9: Vec::new(),
        scenario: String::new(),
        observe: String::new(),
        members: Vec::new(),
        children: Vec::new(),
        fixture: String::new(),
        sha256: String::new(),
        assets: Vec::new(),
        modes: Vec::new(),
    };
    let mut count = 0;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        count += 1;
        if count > MAX_RECORDS {
            return Err(refuse(MAX_RECORDS, count, "gate evidence record"));
        }
        let Some((key, value)) = split_key(line) else {
            return Err("baseline has an unknown field".to_string());
        };
        if value.is_empty() {
            return Err("baseline has an empty field".to_string());
        }
        match key {
            "pin9" => citation.pin9.push(value.to_string()),
            "scenario" => {
                if !citation.scenario.is_empty() && citation.scenario != value {
                    return Err("baseline names two scenarios".to_string());
                }
                citation.scenario = value.to_string();
            }
            "observe" => citation.observe = value.to_string(),
            "member" => citation.members.push(value.to_string()),
            "child" => citation.children.push(value.to_string()),
            "fixture" => citation.fixture = value.to_string(),
            "sha256" => citation.sha256 = value.to_string(),
            "asset" => citation.assets.push(value.to_string()),
            "literal" => {}
            "mode" => {
                let Some((member, allowed)) = value.split_once(' ') else {
                    return Err("baseline mode is missing its value".to_string());
                };
                if member.is_empty() || allowed.is_empty() || allowed.contains(' ') {
                    return Err("baseline mode is missing its value".to_string());
                }
                citation
                    .modes
                    .push((member.to_string(), allowed.to_string()));
            }
            _ => return Err("baseline has an unknown field".to_string()),
        }
    }
    Ok(citation)
}

fn parse_evidence(text: &str) -> Result<Vec<Record>, String> {
    let mut records = Vec::new();
    let mut current = blank_record();
    let mut started = false;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line == "---" {
            push_record(&mut records, &current, started)?;
            current = blank_record();
            started = false;
            continue;
        }
        let Some((key, value)) = split_key(line) else {
            return Err("unknown field".to_string());
        };
        if value.is_empty() {
            return Err("empty field".to_string());
        }
        started = true;
        match key {
            "scenario" => current.scenario = value.to_string(),
            "side" => current.side = value.to_string(),
            "member" => current.member = value.to_string(),
            "child" => current.child = value.to_string(),
            "outcome" => current.outcome = value.to_string(),
            "literal" => current.literal = value.to_string(),
            "mode" => current.mode = value.to_string(),
            "asset" => current.asset = value.to_string(),
            _ => return Err("unknown field".to_string()),
        }
    }
    push_record(&mut records, &current, started)?;
    if records.is_empty() {
        return Err("no result".to_string());
    }
    Ok(records)
}

fn blank_record() -> Record {
    Record {
        scenario: String::new(),
        side: String::new(),
        member: String::new(),
        child: String::new(),
        outcome: String::new(),
        literal: String::new(),
        mode: String::new(),
        asset: String::new(),
    }
}

fn push_record(records: &mut Vec<Record>, current: &Record, started: bool) -> Result<(), String> {
    if !started {
        return Ok(());
    }
    if records.len() == MAX_RECORDS {
        return Err(refuse(
            MAX_RECORDS,
            records.len() + 1,
            "gate evidence record",
        ));
    }
    if current.scenario.is_empty()
        || current.side.is_empty()
        || current.outcome.is_empty()
        || current.literal.is_empty()
        || (current.member.is_empty() && current.child.is_empty())
    {
        return Err("incomplete result".to_string());
    }
    if current.outcome != "pass" && current.outcome != "fail" {
        return Err("outcome is not pass or fail".to_string());
    }
    if current.side != "csharp" && current.side != "ferroan" {
        return Err("side is not csharp or ferroan".to_string());
    }
    records.push(Record {
        scenario: current.scenario.clone(),
        side: current.side.clone(),
        member: current.member.clone(),
        child: current.child.clone(),
        outcome: current.outcome.clone(),
        literal: current.literal.clone(),
        mode: current.mode.clone(),
        asset: current.asset.clone(),
    });
    Ok(())
}

fn split_key(line: &str) -> Option<(&str, &str)> {
    let (key, value) = line.split_once(':')?;
    let key = key.trim();
    if key.is_empty() || key.contains(' ') {
        return None;
    }
    Some((key, value.trim()))
}

fn valid_pin9(value: &str) -> bool {
    let Some((path, span)) = value.rsplit_once(':') else {
        return false;
    };
    if !relative_path(path) || !path.ends_with(".cs") {
        return false;
    }
    let Some((start, end)) = span.split_once('-') else {
        return false;
    };
    let Ok(start) = start.parse::<u32>() else {
        return false;
    };
    let Ok(end) = end.parse::<u32>() else {
        return false;
    };
    start > 0 && end >= start
}

fn relative_path(value: &str) -> bool {
    let path = Path::new(value);
    if value.is_empty() || path.is_absolute() {
        return false;
    }
    path.components()
        .all(|component| matches!(component, Component::Normal(_)))
}

fn valid_hex(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn sha256_file(path: &Path) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    let mut file = File::open(path).map_err(|_| "baseline fixture is absent".to_string())?;
    let mut hasher = Sha256::new();
    let mut chunk = [0u8; 8192];
    let mut total = 0usize;
    loop {
        let read = match file.read(&mut chunk) {
            Ok(read) => read,
            Err(error) => return Err(format!("unreadable ({error})")),
        };
        if read == 0 {
            break;
        }
        total += read;
        if total > MAX_FIXTURE {
            return Err(refuse(MAX_FIXTURE, total, "gate fixture"));
        }
        hasher.update(&chunk[..read]);
    }
    Ok(sha256_hex(&hasher.finalize()))
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hex = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        hex.push_str(&format!("{byte:02x}"));
    }
    hex
}

fn refuse(configured: usize, observed: usize, route: &str) -> String {
    let id = if route == "gate fixture" {
        ferroan_diag::GATE_FIXTURE
    } else if route.starts_with("gate evidence") {
        ferroan_diag::GATE_EVIDENCE
    } else {
        ferroan_diag::GATE_MANIFEST
    };
    ferroan_diag::refuse(
        id,
        ferroan_diag::Kind::Hard,
        configured as u64,
        observed as u64,
        route,
    );
    format!("{route} exceeds {configured} (observed {observed}, limit {id})")
}

fn format_line(entry: &Entry, verdict: Verdict) -> String {
    let baseline = reported_baseline(entry);
    format!(
        "{}\tbaseline={}\tferroan={}\t{}",
        entry.name,
        shown(&baseline),
        shown(&entry.observation),
        verdict.label()
    )
}

/// The report names the citation the comparison used. A required row is tied to
/// the shipped file, so a substituted Pin9 list in the submitted copy is not
/// what a pass claims to have checked.
fn reported_baseline(entry: &Entry) -> String {
    if entry.baseline.is_empty() || !is_required(&entry.name) {
        entry.baseline.clone()
    } else {
        shipped_baseline_path(&entry.name)
    }
}

fn shown(value: &str) -> &str {
    if value.is_empty() { "-" } else { value }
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

fn empty_mark(field: &str) -> String {
    let field = field.trim();
    if field.is_empty() || field == "-" {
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

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    struct Pass {
        root: PathBuf,
        scratch: PathBuf,
        text: String,
    }

    fn row_named(name: &str) -> &'static Row {
        ROWS.iter().find(|row| row.name == name).unwrap()
    }

    const SAMPLE_ASSET: &str = "00000000-0000-0000-0000-000000000001 08dfdffb1101edb61995cb0350c6b667b8da2f26941cc14ac003a54c9c666782";

    fn write_side(root: &Path, relative: &str, row: &Row, side: &str, outcome: &str) {
        write_measured(root, relative, row, side, outcome, None, |key| {
            key.to_string()
        });
    }

    fn write_measured(
        root: &Path,
        relative: &str,
        row: &Row,
        side: &str,
        outcome: &str,
        citation: Option<&Citation>,
        measured: impl Fn(&str) -> String,
    ) {
        let path = root.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let keys = if is_aggregate(row) {
            expected_children(row)
        } else if row.members.is_empty() {
            vec!["sample"]
        } else {
            row.members.to_vec()
        };
        let kind = if is_aggregate(row) { "child" } else { "member" };
        let mut body = String::new();
        for (index, key) in keys.iter().enumerate() {
            if index > 0 {
                body.push_str("---\n");
            }
            let literal = measured(key);
            let mut extra = String::new();
            if let Some(citation) = citation {
                if let Some((_, mode)) = citation.modes.iter().find(|(member, _)| member == key) {
                    extra.push_str(&format!("mode: {mode}\n"));
                }
                if citation.assets.iter().any(|member| member == key) {
                    extra.push_str(&format!("asset: {SAMPLE_ASSET}\n"));
                }
            }
            body.push_str(&format!(
                "scenario: {}\nside: {side}\n{kind}: {key}\noutcome: {outcome}\n{extra}literal: {literal}\n",
                row.name
            ));
        }
        std::fs::write(path, body).unwrap();
    }

    fn measured_value(citation_text: &str, key: &str) -> String {
        let citation = parse_citation(citation_text).unwrap();
        for (member, value) in &citation.modes {
            if member == key {
                return value.clone();
            }
        }
        for line in citation_text.lines() {
            let Some(value) = line.trim().strip_prefix("literal:") else {
                continue;
            };
            let value = value.trim();
            if !value.is_empty() && value != key {
                return value.to_string();
            }
        }
        citation.observe
    }

    fn rel_from_root(root: &Path, path: &Path) -> String {
        path.strip_prefix(root)
            .unwrap()
            .components()
            .map(|component| component.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/")
    }

    fn passing(label: &str) -> Pass {
        let root = crate::repo_root();
        let scratch = root.join(format!(
            ".scratch/tmp/ferroan-gate-{label}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&scratch);
        std::fs::create_dir_all(&scratch).unwrap();
        let mut text = String::new();
        for row in ROWS {
            let cite_rel = format!("xtask/src/gate_baselines/{}.txt", row.name);
            let cite_text = std::fs::read_to_string(root.join(&cite_rel)).unwrap();
            let citation = parse_citation(&cite_text).unwrap();
            let csharp_rel =
                rel_from_root(&root, &scratch.join(format!("{}-csharp.txt", row.name)));
            let ferroan_rel =
                rel_from_root(&root, &scratch.join(format!("{}-ferroan.txt", row.name)));
            write_measured(
                &root,
                &csharp_rel,
                row,
                "csharp",
                "pass",
                Some(&citation),
                |key| measured_value(&cite_text, key),
            );
            write_measured(
                &root,
                &ferroan_rel,
                row,
                "ferroan",
                "pass",
                Some(&citation),
                |key| measured_value(&cite_text, key),
            );
            let index_rel = rel_from_root(&root, &scratch.join(format!("{}.txt", row.name)));
            let mut index = format!(
                "scenario: {}\ncsharp: {csharp_rel}\nferroan: {ferroan_rel}\n",
                row.name
            );
            if !citation.fixture.is_empty() {
                index.push_str(&format!("fixture: {}\n", citation.fixture));
            }
            if !citation.sha256.is_empty() {
                index.push_str(&format!("sha256: {}\n", citation.sha256));
            }
            std::fs::write(root.join(&index_rel), index).unwrap();
            text.push_str(&format!(
                "{} required pass {cite_rel} {index_rel}\n",
                row.name
            ));
        }
        Pass {
            root,
            scratch,
            text,
        }
    }

    fn replace_login(text: &str, line: &str) -> String {
        let mut out = String::new();
        for row in text.lines() {
            if row.starts_with("login ") {
                out.push_str(line);
            } else {
                out.push_str(row);
            }
            out.push('\n');
        }
        out
    }

    fn side_file(pass: &Pass, name: &str, side: &str) -> PathBuf {
        pass.scratch.join(format!("{name}-{side}.txt"))
    }

    #[test]
    fn the_shipped_manifest_is_an_incomplete_run() {
        let failure = evaluate(SHIPPED, &crate::repo_root()).unwrap_err();
        for name in [
            "login",
            "build",
            "all",
            "link",
            "ferrobot",
            "store-swap",
            "oar-replace",
            "oar-merge",
            "edit-dispose-restart",
            "child-seed",
            "non-owner-denial",
            "cache-selection",
        ] {
            assert!(
                failure.faults.contains(&format!("{name}: pending")),
                "{}",
                failure.faults
            );
            assert!(
                failure
                    .faults
                    .contains(&format!("{name}: missing its observation")),
                "{}",
                failure.faults
            );
        }
        assert!(
            !failure.faults.contains("missing member"),
            "{}",
            failure.faults
        );
        assert!(
            !failure.faults.contains("missing child"),
            "{}",
            failure.faults
        );
        assert!(
            !failure.faults.contains("does not name"),
            "{}",
            failure.faults
        );
        assert!(!failure.faults.contains("digest"), "{}", failure.faults);
        assert!(failure.report.contains("\tpending"), "{}", failure.report);
        assert!(!failure.report.contains("\tpass"), "{}", failure.report);
        let entries = parse(SHIPPED).unwrap();
        assert_eq!(entries.len(), ROWS.len());
        assert!(
            entries
                .iter()
                .all(|entry| entry.verdict == Verdict::Pending)
        );
        assert!(entries.iter().all(|entry| entry.observation.is_empty()));
    }

    #[test]
    fn shipped_baselines_name_the_pin9_comparator() {
        let root = crate::repo_root();
        let entries = parse(SHIPPED).unwrap();
        assert_eq!(entries.len(), ROWS.len());
        for (entry, row) in entries.iter().zip(ROWS.iter()) {
            assert_eq!(entry.name, row.name);
            let text = std::fs::read_to_string(root.join(&entry.baseline)).unwrap();
            let citation = parse_citation(&text).unwrap();
            assert_eq!(citation.scenario, row.name);
            assert!(!citation.observe.is_empty(), "{}", row.name);
            if is_aggregate(row) {
                let expected = expected_children(row);
                assert_eq!(citation.children.len(), expected.len(), "{}", row.name);
                for child in &expected {
                    assert!(citation.children.iter().any(|got| got == child), "{child}");
                }
            } else {
                assert!(
                    citation.pin9.iter().all(|pin| valid_pin9(pin)),
                    "{}",
                    row.name
                );
                assert!(!citation.pin9.is_empty(), "{}", row.name);
                assert_eq!(citation.members, row.members, "{}", row.name);
            }
            if !citation.fixture.is_empty() {
                let file = root.join(&citation.fixture);
                assert!(file.is_file(), "{}", file.display());
                if !citation.sha256.is_empty() {
                    let digest = sha256_file(&file).unwrap();
                    assert_eq!(digest, citation.sha256, "{}", citation.fixture);
                }
            }
            if row.name == "oar-replace" || row.name == "oar-merge" {
                let modes = citation
                    .modes
                    .iter()
                    .filter(|(member, _)| member == "loaded-asset")
                    .map(|(_, value)| value.as_str())
                    .collect::<Vec<_>>();
                assert!(modes.contains(&"forced-cache"), "{}", row.name);
                assert!(modes.contains(&"existence-reply"), "{}", row.name);
                assert!(
                    citation
                        .assets
                        .iter()
                        .any(|member| member == "loaded-asset"),
                    "{}",
                    row.name
                );
            }
            if row.name == "build" {
                assert!(citation.pin9.iter().any(|pin| pin.ends_with(":9806-9816")));
                assert!(citation.pin9.iter().any(|pin| pin.ends_with(":9861-9888")));
            }
            if row.name == "non-owner-denial" {
                assert!(
                    citation
                        .pin9
                        .iter()
                        .any(|pin| pin.ends_with("SceneGraph.cs:1505-1536"))
                );
            }
        }
    }

    #[test]
    fn the_gate_table_obligations_are_required() {
        for name in [
            "store-swap",
            "store-reopen",
            "backup-periodic",
            "backup-forced",
            "oar-replace",
            "oar-merge",
            "edit-dispose-restart",
            "cross-backend-reopen",
            "child-seed",
            "non-owner-denial",
            "see-avs",
            "cache-selection",
            "compressed-update",
            "arrival-probes",
            "agent-position",
            "child-throttle",
        ] {
            assert!(is_required(name), "{name}");
        }
        for member in ["unbaked", "upload-replies", "cached-asset", "baked-relog"] {
            assert!(row_named("uploads").members.contains(&member), "{member}");
        }
        for member in ["eastbound", "reverse", "refusal"] {
            assert!(
                row_named("object-cross").members.contains(&member),
                "{member}"
            );
        }
        for member in ["sqlite", "mysql", "pgsql"] {
            assert!(
                row_named("store-swap").members.contains(&member),
                "{member}"
            );
        }
        for member in ["rotate", "texture"] {
            assert!(row_named("build").members.contains(&member), "{member}");
        }
        assert!(
            row_named("non-owner-denial")
                .members
                .contains(&"denied-edit")
        );
        assert!(row_named("oar-replace").members.contains(&"loaded-asset"));
        assert!(row_named("oar-merge").members.contains(&"loaded-asset"));
        assert!(!is_required("rider"));
        assert!(row_named("all").children.contains(&"neighbour"));
    }

    #[test]
    fn registration_accepts_build_and_all_only() {
        use ferroan_bot::register::{Ferroan, get};
        assert!(matches!(get("build").unwrap().ferroan, Ferroan::Allow(26)));
        assert!(matches!(get("all").unwrap().ferroan, Ferroan::Allow(27)));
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
        let pass = passing("complete");
        assert!(evaluate(&pass.text, &pass.root).is_ok());
        let mut text = pass.text.clone();
        text.push_str("sample-optional optional skip - -\n");
        let report = evaluate(&text, &pass.root).unwrap();
        assert!(report.contains("sample-optional\tbaseline=-\tferroan=-\tskip"));
    }

    #[test]
    fn removing_an_entry_fails() {
        let pass = passing("absent");
        let text = pass
            .text
            .lines()
            .filter(|line| !line.starts_with("login "))
            .collect::<Vec<_>>()
            .join("\n");
        let failure = evaluate(&text, &pass.root).unwrap_err();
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
        let pass = passing("skip");
        let failure = evaluate(
            &replace_login(&pass.text, "login required skip - -"),
            &pass.root,
        )
        .unwrap_err();
        assert!(
            failure.faults.contains("login: skipped"),
            "{}",
            failure.faults
        );
    }

    #[test]
    fn a_pass_line_with_no_observation_fails() {
        let pass = passing("no-observation");
        let failure = evaluate(
            &replace_login(&pass.text, "login required pass csharp/login.txt -"),
            &pass.root,
        )
        .unwrap_err();
        assert!(
            failure.faults.contains("login: missing its observation"),
            "{}",
            failure.faults
        );
        assert!(
            !failure
                .report
                .contains("login\tbaseline=csharp/login.txt\tferroan=-\tpass")
        );
    }

    #[test]
    fn a_pending_required_scenario_fails() {
        let pass = passing("pending");
        let failure = evaluate(
            &replace_login(
                &pass.text,
                "login required pending csharp/login.txt ferroan/login.txt",
            ),
            &pass.root,
        )
        .unwrap_err();
        assert!(
            failure.faults.contains("login: pending"),
            "{}",
            failure.faults
        );
    }

    #[test]
    fn a_failed_required_scenario_fails() {
        let pass = passing("failed");
        for side in ["csharp", "ferroan"] {
            let path = side_file(&pass, "login", side);
            let text = std::fs::read_to_string(&path)
                .unwrap()
                .replace("outcome: pass", "outcome: fail");
            std::fs::write(path, text).unwrap();
        }
        let login = pass
            .text
            .lines()
            .find(|line| line.starts_with("login "))
            .unwrap()
            .replacen(" required pass ", " required fail ", 1);
        let failure = evaluate(&replace_login(&pass.text, &login), &pass.root).unwrap_err();
        assert!(
            failure.faults.contains("login: failed"),
            "{}",
            failure.faults
        );
    }

    #[test]
    fn a_pass_whose_evidence_failed_is_a_failure() {
        let pass = passing("evidence-fail");
        let path = side_file(&pass, "login", "csharp");
        let text = std::fs::read_to_string(&path)
            .unwrap()
            .replace("outcome: pass", "outcome: fail");
        std::fs::write(&path, text).unwrap();
        let failure = evaluate(&pass.text, &pass.root).unwrap_err();
        assert!(
            failure.faults.contains("login: failed"),
            "{}",
            failure.faults
        );
        let login = pass
            .text
            .lines()
            .find(|line| line.starts_with("login "))
            .unwrap();
        let observation = login.split_whitespace().nth(4).unwrap();
        assert!(
            failure.report.contains(&format!(
                "login\tbaseline=xtask/src/gate_baselines/login.txt\tferroan={observation}\tfail"
            )),
            "{}",
            failure.report
        );
    }

    #[test]
    fn a_substituted_pin9_citation_reports_the_shipped_baseline() {
        let pass = passing("unknown-pin9");
        let shipped =
            std::fs::read_to_string(pass.root.join("xtask/src/gate_baselines/uploads.txt"))
                .unwrap();
        let rewritten = shipped
            .lines()
            .map(|line| {
                if line.starts_with("pin9:") {
                    "pin9: Unknown.cs:1-2".to_string()
                } else {
                    line.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        let copy_rel = rel_from_root(&pass.root, &pass.scratch.join("uploads-unknown.txt"));
        std::fs::write(pass.root.join(&copy_rel), format!("{rewritten}\n")).unwrap();
        let text = pass
            .text
            .lines()
            .map(|line| {
                if let Some(rest) = line.strip_prefix("uploads required pass ") {
                    let mut parts = rest.split_whitespace();
                    let _baseline = parts.next().unwrap();
                    let index_rel = parts.next().unwrap();
                    format!("uploads required pass {copy_rel} {index_rel}")
                } else {
                    line.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        let report = evaluate(&text, &pass.root).unwrap_or_else(|failure| {
            panic!(
                "substituted pin9 citation should still pass: {}",
                failure.faults
            )
        });
        let line = report
            .lines()
            .find(|line| line.starts_with("uploads\t"))
            .unwrap();
        assert!(
            line.contains("baseline=xtask/src/gate_baselines/uploads.txt\t"),
            "{line}"
        );
        assert!(line.ends_with("\tpass"), "{line}");
        assert!(!line.contains(&copy_rel), "{line}");
        assert!(!report.contains("Unknown.cs"), "{report}");
    }

    #[test]
    fn a_pass_without_a_baseline_fails() {
        let pass = passing("no-baseline");
        let failure = evaluate(
            &replace_login(&pass.text, "login required pass - ferroan/login.txt"),
            &pass.root,
        )
        .unwrap_err();
        assert!(
            failure.faults.contains("login: missing its baseline"),
            "{}",
            failure.faults
        );
    }

    #[test]
    fn a_nominal_pass_with_unrelated_text_fails() {
        let mut text = String::new();
        for row in ROWS {
            text.push_str(&format!("{} required pass arbitrary unrelated\n", row.name));
        }
        let failure = evaluate(&text, &crate::repo_root()).unwrap_err();
        assert!(
            failure.faults.contains("login: baseline is absent"),
            "{}",
            failure.faults
        );
        assert!(
            failure.faults.contains("login: observation is absent"),
            "{}",
            failure.faults
        );
        assert!(!failure.report.contains("\tpass"), "{}", failure.report);
    }

    #[test]
    fn whitespace_does_not_count_as_evidence() {
        let pass = passing("whitespace");
        let failure = evaluate(
            &replace_login(&pass.text, "login required pass \"   \" \"\t \""),
            &pass.root,
        )
        .unwrap_err();
        assert!(
            failure.faults.contains("login: missing its baseline"),
            "{}",
            failure.faults
        );
        assert!(
            failure.faults.contains("login: missing its observation"),
            "{}",
            failure.faults
        );
    }

    #[test]
    fn a_pass_for_the_wrong_scenario_fails() {
        let pass = passing("wrong-scenario");
        let relative = rel_from_root(&pass.root, &side_file(&pass, "login", "csharp"));
        write_side(&pass.root, &relative, row_named("walk"), "csharp", "pass");
        let failure = evaluate(&pass.text, &pass.root).unwrap_err();
        assert!(
            failure
                .faults
                .contains("login: baseline is not a csharp login result"),
            "{}",
            failure.faults
        );
    }

    fn drop_key(path: &Path, key_line: &str) {
        let text = std::fs::read_to_string(path).unwrap();
        let kept = text
            .split("\n---\n")
            .filter(|record| !record.contains(key_line))
            .collect::<Vec<_>>()
            .join("\n---\n");
        std::fs::write(path, kept).unwrap();
    }

    #[test]
    fn a_missing_member_fails() {
        let pass = passing("missing-member");
        drop_key(
            &side_file(&pass, "uploads", "csharp"),
            "member: baked-relog\n",
        );
        let failure = evaluate(&pass.text, &pass.root).unwrap_err();
        assert!(
            failure
                .faults
                .contains("uploads: missing member baked-relog"),
            "{}",
            failure.faults
        );
    }

    #[test]
    fn a_missing_child_fails() {
        let pass = passing("missing-child");
        drop_key(&side_file(&pass, "all", "ferroan"), "child: neighbour\n");
        let failure = evaluate(&pass.text, &pass.root).unwrap_err();
        assert!(
            failure.faults.contains("all: missing child neighbour"),
            "{}",
            failure.faults
        );
    }

    #[test]
    fn a_pass_whose_measured_value_differs_fails() {
        let pass = passing("differs");
        let path = side_file(&pass, "login", "ferroan");
        let text = std::fs::read_to_string(&path)
            .unwrap()
            .replace("literal: login: pass", "literal: login: moved");
        std::fs::write(&path, text).unwrap();
        let failure = evaluate(&pass.text, &pass.root).unwrap_err();
        assert!(
            failure
                .faults
                .contains("login: measured value differs for login"),
            "{}",
            failure.faults
        );
        assert!(
            failure
                .report
                .lines()
                .any(|line| line.starts_with("login\t") && line.ends_with("\tfail")),
            "{}",
            failure.report
        );
    }

    #[test]
    fn a_pass_whose_measurement_is_only_its_label_fails() {
        let pass = passing("label");
        for side in ["csharp", "ferroan"] {
            let path = side_file(&pass, "login", side);
            let text = std::fs::read_to_string(&path)
                .unwrap()
                .replace("literal: login: pass", "literal: login");
            std::fs::write(&path, text).unwrap();
        }
        let failure = evaluate(&pass.text, &pass.root).unwrap_err();
        assert!(
            failure
                .faults
                .contains("login: measured value is only its label"),
            "{}",
            failure.faults
        );
    }

    #[test]
    fn a_pass_that_drops_its_baseline_digest_fails() {
        let pass = passing("untied");
        let path = pass.scratch.join("uploads.txt");
        let text = std::fs::read_to_string(&path)
            .unwrap()
            .lines()
            .filter(|line| !line.starts_with("sha256:"))
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(&path, text).unwrap();
        let failure = evaluate(&pass.text, &pass.root).unwrap_err();
        assert!(
            failure
                .faults
                .contains("uploads: observation is not tied to its baseline"),
            "{}",
            failure.faults
        );
    }

    #[test]
    fn a_substituted_uploads_baseline_is_still_tied_to_the_shipped_file() {
        let pass = passing("substituted");
        let shipped = pass.root.join("xtask/src/gate_baselines/uploads.txt");
        let stripped = std::fs::read_to_string(&shipped)
            .unwrap()
            .lines()
            .filter(|line| {
                let line = line.trim();
                !line.starts_with("fixture:") && !line.starts_with("sha256:")
            })
            .collect::<Vec<_>>()
            .join("\n");
        let copy_rel = rel_from_root(&pass.root, &pass.scratch.join("uploads-stripped.txt"));
        std::fs::write(pass.root.join(&copy_rel), format!("{stripped}\n")).unwrap();
        let index = pass.scratch.join("uploads.txt");
        let index_text = std::fs::read_to_string(&index)
            .unwrap()
            .lines()
            .filter(|line| !line.starts_with("fixture:") && !line.starts_with("sha256:"))
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(&index, format!("{index_text}\n")).unwrap();
        let text = pass
            .text
            .lines()
            .map(|line| {
                if let Some(rest) = line.strip_prefix("uploads required pass ") {
                    let mut parts = rest.split_whitespace();
                    let _baseline = parts.next().unwrap();
                    let index_rel = parts.next().unwrap();
                    format!("uploads required pass {copy_rel} {index_rel}")
                } else {
                    line.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        let failure = evaluate(&text, &pass.root).unwrap_err();
        assert!(
            failure
                .faults
                .contains("uploads: observation is not tied to its baseline"),
            "{}",
            failure.faults
        );
    }

    #[test]
    fn the_same_archive_mode_with_a_different_asset_fails() {
        let pass = passing("asset-differs");
        let path = side_file(&pass, "oar-replace", "ferroan");
        let text = std::fs::read_to_string(&path).unwrap().replace(
            "00000000-0000-0000-0000-000000000001",
            "00000000-0000-0000-0000-000000000002",
        );
        std::fs::write(&path, text).unwrap();
        let failure = evaluate(&pass.text, &pass.root).unwrap_err();
        assert!(
            failure
                .faults
                .contains("oar-replace: measured asset differs for loaded-asset"),
            "{}",
            failure.faults
        );
    }

    #[test]
    fn the_same_archive_mode_with_no_asset_fails() {
        let pass = passing("asset-missing");
        let path = side_file(&pass, "oar-merge", "csharp");
        let text = std::fs::read_to_string(&path)
            .unwrap()
            .lines()
            .filter(|line| !line.starts_with("asset:"))
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(&path, format!("{text}\n")).unwrap();
        let failure = evaluate(&pass.text, &pass.root).unwrap_err();
        assert!(
            failure
                .faults
                .contains("oar-merge: measured asset is absent for loaded-asset"),
            "{}",
            failure.faults
        );
    }

    #[test]
    fn marking_a_required_scenario_optional_fails() {
        let pass = passing("optional");
        let failure = evaluate(
            &replace_login(&pass.text, "login optional skip - -"),
            &pass.root,
        )
        .unwrap_err();
        assert!(
            failure.faults.contains("login: marked optional"),
            "{}",
            failure.faults
        );
    }

    #[test]
    fn an_unknown_required_name_fails_and_an_optional_one_may_skip() {
        let pass = passing("rider");
        let mut extra = pass.text.clone();
        extra.push_str("rider required pass arbitrary unrelated\n");
        let failure = evaluate(&extra, &pass.root).unwrap_err();
        assert!(
            failure.faults.contains("rider: not a gate scenario"),
            "{}",
            failure.faults
        );
        assert!(!is_required("rider"));
    }

    #[test]
    fn optional_pending_and_fail_do_not_pass() {
        let pass = passing("optional-status");
        let mut pending = pass.text.clone();
        pending.push_str("sample-optional optional pending - -\n");
        let failure = evaluate(&pending, &pass.root).unwrap_err();
        assert!(
            failure.faults.contains("sample-optional: pending"),
            "{}",
            failure.faults
        );
        let csharp = rel_from_root(&pass.root, &pass.scratch.join("sample-csharp.txt"));
        let ferroan = rel_from_root(&pass.root, &pass.scratch.join("sample-ferroan.txt"));
        let extra = Row {
            name: "sample-optional",
            members: &[],
            children: &[],
        };
        write_side(&pass.root, &csharp, &extra, "csharp", "fail");
        write_side(&pass.root, &ferroan, &extra, "ferroan", "fail");
        let mut failed = pass.text.clone();
        failed.push_str(&format!(
            "sample-optional optional fail {csharp} {ferroan}\n"
        ));
        let failure = evaluate(&failed, &pass.root).unwrap_err();
        assert!(
            failure.faults.contains("sample-optional: failed"),
            "{}",
            failure.faults
        );
    }

    #[test]
    fn a_duplicate_name_fails() {
        let pass = passing("duplicate");
        let login = pass
            .text
            .lines()
            .find(|line| line.starts_with("login "))
            .unwrap();
        let mut text = pass.text.clone();
        text.push_str(login);
        text.push('\n');
        let failure = evaluate(&text, &pass.root).unwrap_err();
        assert!(
            failure.faults.contains("login: duplicate"),
            "{}",
            failure.faults
        );
    }

    #[test]
    fn an_oversized_manifest_is_refused() {
        let text = "x".repeat(MAX_BYTES + 1);
        let failure = evaluate(&text, &crate::repo_root()).unwrap_err();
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
        let failure = evaluate(&text, &crate::repo_root()).unwrap_err();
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
        let text = format!("login required pass \"{field}\" ferroan/login.txt\n");
        let failure = evaluate(&text, &crate::repo_root()).unwrap_err();
        assert!(
            failure.faults.contains("gate.manifest"),
            "{}",
            failure.faults
        );
    }

    #[test]
    fn an_oversized_evidence_file_is_refused() {
        let pass = passing("oversize");
        let mut body = String::new();
        while body.len() <= MAX_EVIDENCE {
            body.push('x');
        }
        std::fs::write(side_file(&pass, "login", "csharp"), body).unwrap();
        let failure = evaluate(&pass.text, &pass.root).unwrap_err();
        assert!(
            failure.faults.contains("gate.evidence"),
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
}

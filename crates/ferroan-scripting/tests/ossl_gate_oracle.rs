// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Compares the OSSL gate with the verdicts `tools/ossl-gate-oracle` recorded
//! from the pinned `OsslGate.cs` (P4.16).
//!
//! The fixtures under `fixtures/ossl-gate` are generated at the revision in
//! `shipped.txt` (the REFERENCES.md main pin) by compiling the pin's
//! `OsslGate.cs` from the task-owned checkout and running it over a matrix of
//! `[OSSL]` configurations and scene facts. They are C# evidence, not a Ferroan
//! round trip: this test feeds the same configurations to `ferroan-scripting`'s
//! gate and compares every master switch, threat maximum, verdict and thrown
//! text, plus the parse warnings the pin logged.
//!
//! `cases.txt` holds the synthetic configurations; each block carries the gate's
//! answers and the facts the decision reads. `shipped.txt` holds the shipped
//! `config-include/osslDefaultEnable.ini` under an empty scene — the row's
//! [`NoWorld`] stub. The shipped case reconstructs the `[OSSL]` section from
//! `fixtures/config/region-shipped/resolved.txt`, the committed Nini-resolved
//! dump of the region config at the same pin; the config oracle test proves that
//! dump matches Nini, so the reconstruction is the pin's resolved section.
//!
//! `digest.txt` is SHA-256 of `cases.txt` and `shipped.txt` joined; the first
//! test checks it so a hand edit fails before any verdict is compared.

// Integration tests are a test crate; the production lints stay on the library.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use ferroan_config::Config;
use ferroan_scripting::{
    CallContext, ItemFacts, LandFacts, NoWorld, OsslConfigError, OsslError, OsslGate, OsslWorld,
    ThreatLevel,
};
use sha2::{Digest, Sha256};
use uuid::Uuid;

/// The pin the fixtures were generated at (REFERENCES.md main row).
const PIN: &str = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";

/// The host owner and position the oracle used for every call.
const HOST: &str = "00000000-0000-0000-0000-000000000001";

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/ossl-gate")
        .join(name)
}

fn config_fixture(relative: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/config")
        .join(relative)
}

#[test]
fn the_fixtures_are_intact() {
    let cases = std::fs::read(fixture("cases.txt")).expect("cases.txt");
    let shipped = std::fs::read(fixture("shipped.txt")).expect("shipped.txt");
    let mut joined = cases;
    joined.extend_from_slice(&shipped);
    let digest = format!("{:x}", Sha256::digest(&joined));
    let recorded = std::fs::read_to_string(fixture("digest.txt")).expect("digest.txt");
    assert_eq!(digest, recorded.trim(), "fixtures/ossl-gate digest");
}

#[test]
fn the_gate_answers_every_recorded_case() {
    let cases = parse_cases();
    // The three docs count the matrix at 62 cases, and `generate` rewrites
    // digest.txt in the same run, so the digest cannot catch a regenerated
    // fixture that lost cases — the exact count and the IDs this item's
    // review rounds added are asserted here instead of a loose floor.
    assert_eq!(cases.len(), 62, "the oracle matrix carries 62 cases");
    let ids: Vec<&str> = cases.iter().map(|case| case.id.as_str()).collect();
    for expected in [
        "creator-not-owner-no-modify",
        "estate-owner-grants-the-item-owner",
        "estate-owner-refuses-the-host-owner",
        "estate-manager-grants-the-item-owner",
        "estate-manager-refuses-the-host-owner",
        "grid-god-grants-the-item-owner",
        "grid-god-refuses-the-host-owner",
        "god-grants-the-item-owner",
        "god-refuses-the-host-owner",
        "active-god-grants-the-item-owner",
        "active-god-refuses-the-host-owner",
        "padded-allow-boolean",
        "padded-master-boolean",
    ] {
        assert!(ids.contains(&expected), "the matrix lost {expected}");
    }
    for case in &cases {
        run_case(case);
    }
}

#[test]
fn the_gate_answers_the_shipped_config_as_the_pin_does() {
    let text = std::fs::read_to_string(fixture("shipped.txt")).expect("shipped.txt");
    let mut pin = None;
    let mut gate_line = None;
    let mut master = None;
    let mut calls = Vec::new();
    let mut warns = Vec::new();
    for line in text.lines() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix("pin ") {
            pin = Some(rest.to_owned());
        } else if let Some(rest) = line.strip_prefix("gate ") {
            let (enabled, word) = rest.split_once(' ').expect("gate enabled and word");
            gate_line = Some((enabled == "true", word.to_owned()));
        } else if let Some(rest) = line.strip_prefix("master ") {
            master = Some(parse_answer(rest));
        } else if let Some(rest) = line.strip_prefix("test ") {
            let (level, function, expect) = split_call(rest);
            calls.push((level, function, expect));
        } else if let Some(rest) = line.strip_prefix("warn ") {
            warns.push(unescape(rest));
        } else {
            panic!("unexpected shipped line {line:?}");
        }
    }
    assert_eq!(
        pin.as_deref(),
        Some(PIN),
        "shipped.txt was generated at the pin"
    );
    let (enabled, word) = gate_line.expect("shipped.txt gate line");

    // Reconstruct the [OSSL] section the gate reads from the committed
    // Nini-resolved dump. Only the keys the gate reads are kept; the include
    // directives and leftover macros in the dump are never consulted.
    let resolved = std::fs::read_to_string(config_fixture("region-shipped/resolved.txt"))
        .expect("fixtures/config/region-shipped/resolved.txt");
    let mut ini = String::from("[OSSL]\n");
    let mut kept = 0;
    for line in resolved.lines() {
        let mut fields = line.split('\t');
        let (Some(section), Some(key), Some(value)) = (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        if fields.next().is_some() {
            panic!("resolved row has more than three fields: {line:?}");
        }
        if section != "OSSL" {
            continue;
        }
        let gate_key = key == "AllowOSFunctions"
            || key == "PermissionErrorToOwner"
            || key == "OSFunctionThreatLevel"
            || key.starts_with("Allow_")
            || key.starts_with("Creators_");
        if !gate_key {
            continue;
        }
        // The gate keys hold no escape sequences in the dump (the values are
        // words, `true`/`false` and comma lists), so the stored value is the
        // value Nini resolved.
        ini.push_str(key);
        ini.push_str(" = ");
        ini.push_str(value);
        ini.push('\n');
        kept += 1;
    }
    assert!(kept >= 128, "expected the shipped [OSSL] keys, kept {kept}");

    let config = Config::parse(&ini).expect("reconstructed [OSSL]");
    let gate = OsslGate::new(&config).expect("shipped gate");
    assert_eq!(gate.enabled(), enabled, "shipped master switch");
    assert_eq!(
        gate.max_threat_level().word(),
        word.as_str(),
        "shipped threat max"
    );

    // The oracle ran every call against an empty scene with no item, and the
    // pin logged its parse warnings as the calls parsed each line; capture the
    // same events so the shipped case compares the warning text and order too.
    let world = NoWorld;
    let context = CallContext {
        host_owner: uuid(HOST),
        host_position: [12.5, 40.0, 23.0],
        item: None,
    };
    let store = WarnStore(Arc::new(Mutex::new(Vec::new())));
    tracing::subscriber::with_default(store.clone(), || {
        match master.expect("shipped master answer") {
            Expect::Ok => gate.check().expect("shipped master"),
            Expect::Denied(message) => match gate.check() {
                Err(OsslError::Denied { message: got }) => assert_eq!(got, message),
                other => panic!("shipped master: {other:?}"),
            },
        }
        for (level, function, expect) in &calls {
            let got = gate.test(*level, function, &context, &world);
            match expect {
                Expect::Ok => assert!(got.is_ok(), "{function}: {got:?}"),
                Expect::Denied(message) => match got {
                    Err(OsslError::Denied { message: got }) => {
                        assert_eq!(&got, message, "{function}")
                    }
                    other => panic!("{function}: {other:?}"),
                },
            }
        }
    });
    let logged = store.0.lock().expect("warn store");
    assert_eq!(&*logged, &warns, "shipped warnings");
}

// ── The case file ────────────────────────────────────────────────────────────

struct Facts {
    id: String,
    ini: String,
    host_owner: Uuid,
    host_position: [f32; 3],
    item: Option<ItemFacts>,
    land: Option<LandFacts>,
    estate_owner: Uuid,
    estate_managers: Vec<Uuid>,
    grid_gods: Vec<Uuid>,
    admins: Vec<Uuid>,
    presence: Vec<(Uuid, bool, bool)>,
    construct_error: bool,
    gate: Option<(bool, String)>,
    calls: Vec<Call>,
    warns: Vec<String>,
}

impl Facts {
    fn new(id: &str) -> Self {
        Self {
            id: id.to_owned(),
            ini: String::new(),
            host_owner: Uuid::nil(),
            host_position: [0.0; 3],
            item: None,
            land: None,
            estate_owner: Uuid::nil(),
            estate_managers: Vec::new(),
            grid_gods: Vec::new(),
            admins: Vec::new(),
            presence: Vec::new(),
            construct_error: false,
            gate: None,
            calls: Vec::new(),
            warns: Vec::new(),
        }
    }

    fn field(&mut self, line: &str) {
        if let Some(rest) = line.strip_prefix("ini ") {
            self.ini = unescape(rest);
        } else if let Some(rest) = line.strip_prefix("host ") {
            let mut parts = rest.split(' ');
            self.host_owner = uuid(parts.next().expect("host uuid"));
            self.host_position = [
                parts.next().expect("host x").parse().expect("host x"),
                parts.next().expect("host y").parse().expect("host y"),
                parts.next().expect("host z").parse().expect("host z"),
            ];
        } else if let Some(rest) = line.strip_prefix("item ") {
            if rest != "none" {
                let mut parts = rest.split(' ');
                self.item = Some(ItemFacts {
                    owner_id: uuid(parts.next().expect("item owner")),
                    creator_id: uuid(parts.next().expect("item creator")),
                    group_id: uuid(parts.next().expect("item group")),
                    current_permissions: parts
                        .next()
                        .expect("item permissions")
                        .parse()
                        .expect("item permissions"),
                });
            }
        } else if let Some(rest) = line.strip_prefix("land ") {
            if rest != "none" {
                let mut parts = rest.split(' ');
                self.land = Some(LandFacts {
                    owner_id: uuid(parts.next().expect("land owner")),
                    group_id: uuid(parts.next().expect("land group")),
                });
            }
        } else if let Some(rest) = line.strip_prefix("estate ") {
            let (owner, managers) = rest.split_once(' ').expect("estate owner and managers");
            self.estate_owner = uuid(owner);
            self.estate_managers = uuid_list(managers);
        } else if let Some(rest) = line.strip_prefix("gridgods ") {
            self.grid_gods = uuid_list(rest);
        } else if let Some(rest) = line.strip_prefix("admins ") {
            self.admins = uuid_list(rest);
        } else if let Some(rest) = line.strip_prefix("presence ") {
            self.presence = if rest == "none" {
                Vec::new()
            } else {
                rest.split(',')
                    .map(|entry| {
                        let (id, state) = entry.split_once(':').expect("presence uuid:state");
                        (uuid(id), state.contains('d'), state.contains('g'))
                    })
                    .collect()
            };
        } else if line == "construct-error" {
            self.construct_error = true;
        } else if let Some(rest) = line.strip_prefix("gate ") {
            let (enabled, word) = rest.split_once(' ').expect("gate enabled and word");
            self.gate = Some((enabled == "true", word.to_owned()));
        } else if let Some(rest) = line.strip_prefix("master ") {
            self.calls.push(Call {
                kind: Kind::Master,
                level: ThreatLevel::None,
                function: String::new(),
                expect: parse_answer(rest),
            });
        } else if let Some(rest) = line.strip_prefix("test ") {
            let (level, function, expect) = split_call(rest);
            self.calls.push(Call {
                kind: Kind::Test,
                level,
                function,
                expect,
            });
        } else if let Some(rest) = line.strip_prefix("check ") {
            let (level, function, expect) = split_call(rest);
            self.calls.push(Call {
                kind: Kind::Check,
                level,
                function,
                expect,
            });
        } else if let Some(rest) = line.strip_prefix("warn ") {
            self.warns.push(unescape(rest));
        } else {
            panic!("{}: unknown case line {line:?}", self.id);
        }
    }
}

enum Kind {
    Master,
    Test,
    Check,
}

struct Call {
    kind: Kind,
    level: ThreatLevel,
    function: String,
    expect: Expect,
}

#[derive(Debug, PartialEq, Eq)]
enum Expect {
    Ok,
    Denied(String),
}

fn parse_cases() -> Vec<Facts> {
    let text = std::fs::read_to_string(fixture("cases.txt")).expect("cases.txt");
    let mut out = Vec::new();
    let mut current: Option<Facts> = None;
    for line in text.lines() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(id) = line.strip_prefix("case ") {
            assert!(current.is_none(), "a case block did not close before {id}");
            current = Some(Facts::new(id));
            continue;
        }
        if line == "end" {
            out.push(current.take().expect("end outside a case block"));
            continue;
        }
        current
            .as_mut()
            .expect("line outside a case block")
            .field(line);
    }
    assert!(current.is_none(), "a case block did not close");
    out
}

fn run_case(case: &Facts) {
    let config = Config::parse(&case.ini).unwrap_or_else(|e| panic!("{}: parse {e}", case.id));
    if case.construct_error {
        // The pin's constructor throws when Nini's GetBoolean raises; Ferroan
        // answers the structured error instead. The exact section, key and value
        // are pinned by the unit test `a_garbage_boolean_is_a_structured_error`.
        let error =
            OsslGate::new(&config).expect_err(&format!("{}: expected a construct error", case.id));
        assert!(
            matches!(error, OsslConfigError::Boolean { .. }),
            "{}: {error:?}",
            case.id
        );
        assert!(case.calls.is_empty() && case.gate.is_none(), "{}", case.id);
        return;
    }
    let gate = OsslGate::new(&config).unwrap_or_else(|e| panic!("{}: gate {e}", case.id));
    let (enabled, word) = case.gate.as_ref().expect("case without a gate line");
    assert_eq!(gate.enabled(), *enabled, "{} master switch", case.id);
    assert_eq!(
        gate.max_threat_level().word(),
        word.as_str(),
        "{} threat maximum",
        case.id
    );

    let world = FactWorld {
        land: case.land,
        estate_owner: case.estate_owner,
        estate_managers: &case.estate_managers,
        grid_gods: &case.grid_gods,
        admins: &case.admins,
        presence: &case.presence,
    };
    let context = CallContext {
        host_owner: case.host_owner,
        host_position: case.host_position,
        item: case.item.as_ref(),
    };

    // The pin logged its parse warnings as the calls parsed each line; capture
    // the same events here so the warning text and order are compared too.
    let store = WarnStore(Arc::new(Mutex::new(Vec::new())));
    tracing::subscriber::with_default(store.clone(), || {
        for call in &case.calls {
            let got = match call.kind {
                Kind::Master => gate.check(),
                Kind::Test => gate.test(call.level, &call.function, &context, &world),
                Kind::Check => gate.check_call(call.level, &call.function, &context, &world),
            };
            let expect = answer_of(&got);
            assert_eq!(
                &expect,
                &call.expect,
                "{} {} {}",
                case.id,
                describe(call),
                call.function
            );
        }
    });
    let logged = store.0.lock().expect("warn store");
    assert_eq!(&*logged, &case.warns, "{} warnings", case.id);
}

fn describe(call: &Call) -> &'static str {
    match call.kind {
        Kind::Master => "master",
        Kind::Test => "test",
        Kind::Check => "check",
    }
}

fn answer_of(result: &Result<(), OsslError>) -> Expect {
    match result {
        Ok(()) => Expect::Ok,
        Err(OsslError::Denied { message }) => Expect::Denied(message.clone()),
        Err(other) => panic!("unexpected error {other:?}"),
    }
}

/// The scene facts the decision reads, mirrored from the oracle's `BuildWorld`.
/// `land` answers the one parcel for any position; the estate owner is the owner
/// or a manager; the god checks read the sets; `active_god` needs a present,
/// not-deleted, god presence.
struct FactWorld<'a> {
    land: Option<LandFacts>,
    estate_owner: Uuid,
    estate_managers: &'a [Uuid],
    grid_gods: &'a [Uuid],
    admins: &'a [Uuid],
    presence: &'a [(Uuid, bool, bool)],
}

impl OsslWorld for FactWorld<'_> {
    fn land(&self, _position: [f32; 3]) -> Option<LandFacts> {
        self.land
    }

    fn estate_owner(&self) -> Option<Uuid> {
        // The fixture's estate fact is always a concrete UUID: the pin's
        // `RegionInfo` never lacks estate settings.
        Some(self.estate_owner)
    }

    fn is_estate_manager_or_owner(&self, caller: Uuid) -> bool {
        caller == self.estate_owner || self.estate_managers.contains(&caller)
    }

    fn is_grid_god(&self, caller: Uuid) -> bool {
        self.grid_gods.contains(&caller)
    }

    fn is_administrator(&self, caller: Uuid) -> bool {
        self.admins.contains(&caller)
    }

    fn active_god(&self, caller: Uuid) -> bool {
        self.presence
            .iter()
            .any(|(id, deleted, god)| *id == caller && !*deleted && *god)
    }
}

// ── Fixture text helpers ──────────────────────────────────────────────────────

fn split_call(rest: &str) -> (ThreatLevel, String, Expect) {
    let first = rest.find(' ').expect("threat word and function");
    let level = level(&rest[..first]);
    let after = &rest[first + 1..];
    let second = after.find(' ').expect("function and answer");
    let function = after[..second].to_owned();
    let expect = parse_answer(&after[second + 1..]);
    (level, function, expect)
}

fn parse_answer(answer: &str) -> Expect {
    if answer == "ok" {
        Expect::Ok
    } else if let Some(rest) = answer.strip_prefix("denied ") {
        Expect::Denied(unescape(rest))
    } else {
        panic!("unknown answer {answer:?}");
    }
}

fn level(word: &str) -> ThreatLevel {
    match word {
        "NoAccess" => ThreatLevel::NoAccess,
        "None" => ThreatLevel::None,
        "Nuisance" => ThreatLevel::Nuisance,
        "VeryLow" => ThreatLevel::VeryLow,
        "Low" => ThreatLevel::Low,
        "Moderate" => ThreatLevel::Moderate,
        "High" => ThreatLevel::High,
        "VeryHigh" => ThreatLevel::VeryHigh,
        "Severe" => ThreatLevel::Severe,
        other => panic!("unknown threat word {other:?}"),
    }
}

fn uuid_list(field: &str) -> Vec<Uuid> {
    if field == "none" {
        Vec::new()
    } else {
        field.split(',').map(uuid).collect()
    }
}

fn uuid(text: &str) -> Uuid {
    text.parse()
        .unwrap_or_else(|error| panic!("UUID {text:?}: {error}"))
}

/// Reverse of the oracle's `Escape`: `\\`, `\n`, `\r` and `\t` stand for the
/// byte, a backslash for anything else.
fn unescape(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('\\') => out.push('\\'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

// ── Warning capture ───────────────────────────────────────────────────────────

#[derive(Clone)]
struct WarnStore(Arc<Mutex<Vec<String>>>);

impl tracing::Subscriber for WarnStore {
    fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
        *metadata.level() == tracing::Level::WARN
    }
    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }
    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        let mut message = String::new();
        event.record(&mut Message(&mut message));
        if let Ok(mut guard) = self.0.lock() {
            guard.push(message);
        }
    }
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

struct Message<'a>(&'a mut String);

impl tracing::field::Visit for Message<'_> {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        if field.name() == "message" {
            self.0.push_str(value);
        }
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            self.0.push_str(&format!("{value:?}"));
        }
    }
}

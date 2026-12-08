// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! P4.28a1 and P4.28a5: the conformance cases of the Phase 4 plan's
//! conformance paragraph, run as shipped on Ferroan's `Executor` host through
//! the shim.
//!
//! These tests exist only under the crate's `conformance` feature: that
//! feature carries the test-only part of the shim, so the default library
//! has neither the native entry nor the `ScriptThread::run_conformance`
//! command. `cargo xtask check` runs them with the feature on; a plain
//! `cargo test -p ferroan-scripting` without the feature compiles this file
//! to nothing.
//!
//! The scripts are read from the pinned `slua` tree the build stages under
//! `OUT_DIR` (`slua-src/tests/conformance`), at `a02d459aa0cb64a4c2b3dd4d841e67ba4a01d9b1`
//! (docs/REFERENCES.md). They are not edited. The digest file records what
//! the pin ships. The pass of the values, memory-hygiene, ruleset and Table
//! Clone OoM cases is the script's `OK`, which `tests/SLConformance.test.cpp`
//! at that pin requires of the bare VM — Table Clone OoM's `OK` at its
//! pinned 200-byte limit is the refused clone caught by the script's own
//! `pcall`, the bare VM's result at that limit; the pass of Weak Table OoM
//! is the `not enough memory` fault its pinned 48,000-byte limit produces
//! on this host, the regime the engine-default flags leave it in. The host
//! is not that bare VM: the shim's test-only part registers `integer`,
//! `collectgarbage`, `give_uuid` and `give_quaternion` for every case, plus
//! what the P4.28a5 cases' own registrations add, the environment carries
//! the constant globals and the `luaopen_ll` testing helpers, and
//! `LLEvents` and `LLTimers` stay with the `Executor`.

#![cfg(feature = "conformance")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use ferroan_diag::SCRIPT_CONFORMANCE_RESULT;
use ferroan_scripting::{ConformanceCase, ScriptThread};
use sha2::{Digest, Sha256};

/// The scripts the cases run, in the order the digest file lists them. The
/// first four are the P4.28a1 cases; `uuid.lua` and `quaternion.lua` call
/// the test-only `give_uuid` and `give_quaternion`, the other two copy no C
/// function. The last four are the P4.28a5 memory cases: memory hygiene
/// copies no C function, the two OoM cases register `change_memcat`, and
/// `ruleset_builder_collection.lua` calls the registered `ruleset_apply` and
/// `ruleset_serialize_rel`.
const SCRIPTS: [&str; 8] = [
    "uuid_table_keys.lua",
    "uuid.lua",
    "quaternion.lua",
    "slfunctions.lua",
    "memory_hygiene.lua",
    "table_clone_oom.lua",
    "weak_table_oom.lua",
    "ruleset_builder_collection.lua",
];

fn pinned_script(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("OUT_DIR"))
        .join("slua-src")
        .join("tests")
        .join("conformance")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn sha256(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/slua-conformance")
        .join(name)
}

#[test]
fn the_scripts_are_the_pinned_ones() {
    let digest = std::fs::read_to_string(fixture("digest.sha256")).unwrap();
    let mut rows = digest
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'));
    for name in SCRIPTS {
        let row = rows
            .next()
            .unwrap_or_else(|| panic!("missing digest row for {name}"));
        let (want, listed) = row
            .split_once("  ")
            .unwrap_or_else(|| panic!("bad digest row {row}"));
        assert_eq!(listed.trim(), name);
        assert_eq!(sha256(&pinned_script(name)), want, "{name}");
    }
    assert!(
        rows.next().is_none(),
        "the digest file lists a script past the {}",
        SCRIPTS.len()
    );
}

fn runs_ok(name: &str, case: ConformanceCase) {
    let script = pinned_script(name);
    let mut worker = ScriptThread::start().unwrap();
    let run = worker
        .run_conformance(&script, case)
        .unwrap_or_else(|error| {
            panic!("{name} did not pass: {error}");
        });
    assert_eq!(run.result, b"OK", "{name} did not return OK");
    worker.stop().unwrap();
}

/// The refusal count for one limit id in the process-wide ferroan-diag
/// readout: the `ferroan_limit_hits_total` row `ferroan_diag::refuse`
/// increments for the id, the same reading the other crates' refusal tests
/// take. Zero when this process has not refused that id yet.
fn refuse_hits(id: &str) -> u64 {
    let needle = format!("ferroan_limit_hits_total{{limit=\"{id}\",action=\"refuse\"}} ");
    ferroan_diag::metrics()
        .lines()
        .find_map(|line| line.strip_prefix(&needle))
        .and_then(|rest| rest.trim().parse().ok())
        .unwrap_or(0)
}

/// Serializes the conformance-result readout windows in this file. The
/// counter is process-wide, so every test that triggers a
/// `script.conformance-result` refusal holds this guard across its own
/// `before`/`after` reads: no other test's increment can land between them,
/// and the delta a test asserts belongs to its call alone. Poison is not
/// carried forward, so one failed test does not blind the next window.
fn refusal_series() -> &'static Mutex<()> {
    static SERIES: OnceLock<Mutex<()>> = OnceLock::new();
    SERIES.get_or_init(|| Mutex::new(()))
}

#[test]
fn uuid_table_keys_passes_with_ok() {
    runs_ok("uuid_table_keys.lua", ConformanceCase::Value);
}

#[test]
fn push_uuid_string_passes_with_ok() {
    runs_ok("uuid.lua", ConformanceCase::Value);
}

#[test]
fn push_quaternion_passes_with_ok() {
    runs_ok("quaternion.lua", ConformanceCase::Value);
}

#[test]
fn slfunctions_passes_with_ok() {
    runs_ok("slfunctions.lua", ConformanceCase::Value);
}

// The four P4.28a5 memory cases below. Memory hygiene and
// ruleset_builder_collection expect `OK` with the host's raised limit (the
// bare VM ran both with no limit). The two OoM cases run at the limits
// their pinned setups charged (`SLConformance.test.cpp` 1213, 1251), not at
// the corpus limit: Table Clone OoM's clone is refused at 200 bytes and the
// script's `pcall` catches the refusal, so its `OK` is the bare VM's own
// result and the refusal's evidence; Weak Table OoM's second fill is
// refused at 48000 with nothing to catch it — the engine-default flags
// leave the pinned `SLuaEagerWeakClear` (1247) off, and the script's own
// comment names the regime ("Before eager weak clearing this OOMs on the
// second fill") — so it faults with the engine's memory label. A fault
// that stops on the script's own code carries the script's message, which
// tells that assert apart from a registration the run never reached:
// without `change_memcat` the OoM cases would fault on a nil global call,
// and without the ruleset registrations the collection case would fault
// the same way instead of returning OK.

#[test]
fn memory_hygiene_passes_with_ok() {
    runs_ok("memory_hygiene.lua", ConformanceCase::MemoryHygiene);
}

#[test]
fn ruleset_builder_collection_passes_with_ok() {
    runs_ok(
        "ruleset_builder_collection.lua",
        ConformanceCase::RulesetBuilderCollection,
    );
}

/// Table Clone OoM runs at its pinned 200-byte limit
/// (`SLConformance.test.cpp` 1213) and passes with the script's `OK`: the
/// clone's allocation is refused (`Script::memoryLimitCallback`,
/// `Script.cpp` 981-1031), the script's `pcall` catches the `LUA_ERRMEM`,
/// `assert(not pcall(table.clone, foo))` holds, and the chunk returns
/// "OK" — the bare VM's own result at that limit. The `OK` is the refusal's
/// evidence: a host that refused nothing (the raised 512 KiB corpus limit)
/// would let the clone succeed, fail the script's own assert at line 5, and
/// fault instead.
#[test]
fn table_clone_oom_passes_with_ok_at_its_pinned_limit() {
    let script = pinned_script("table_clone_oom.lua");
    let mut worker = ScriptThread::start().unwrap();
    let run = worker
        .run_conformance(&script, ConformanceCase::TableCloneOom)
        .expect("the refused clone is caught by the script's pcall, so the chunk completes");
    assert_eq!(run.result, b"OK", "the script passes with its own OK");
    worker.stop().unwrap();
}

/// Weak Table OoM runs at its pinned 48,000-byte limit
/// (`SLConformance.test.cpp` 1251) and faults with the engine's memory
/// label: the engine-default flags leave the pinned `SLuaEagerWeakClear`
/// (1247) off, the dead table's weak entry survives the heap walk, both
/// fills cannot fit at once, and the second fill's allocation at line 20 is
/// refused with no `pcall` to catch it — the fault the script's own comment
/// names. The text is the specific fault, not any assertion failure: a
/// `LUA_ERRMEM` fault's extended string starts with the fault string
/// itself, so the entry writes the label alone, and a host at the raised
/// 512 KiB limit would refuse nothing and stop at the script's line-22
/// assert instead.
#[test]
fn weak_table_oom_faults_with_not_enough_memory() {
    let script = pinned_script("weak_table_oom.lua");
    let mut worker = ScriptThread::start().unwrap();
    let error = worker
        .run_conformance(&script, ConformanceCase::WeakTableOom)
        .expect_err("the 48,000-byte limit refuses the second fill");
    let text = error.to_string();
    assert!(
        text.contains("not enough memory"),
        "the fault is the refused allocation's, the engine's memory label: {text}"
    );
    assert!(
        !text.contains("assertion failed!"),
        "the fault is the refusal, not the script's own assert: {text}"
    );
    worker.stop().unwrap();
}

/// A refused allocation faults with the engine's memory label alone: a
/// `LUA_ERRMEM` fault's extended string starts with the fault string
/// itself (`Script.cpp` 505-527 — the label `LUA_MEMERRMSG` is the
/// message, then the traceback), so the entry appends the extended string
/// only when it adds to the label, and the label appears exactly once. The
/// pinned Weak Table OoM case now produces this fault from its own script
/// (its second fill refused at the pinned 48,000-byte limit); the probe
/// stays on the values case as the test literal for a single top-level
/// allocation past the corpus limit itself, with no `pcall` to catch the
/// refusal. Appending the extended string without the prefix check would
/// repeat the label and fail the count below.
#[test]
fn a_refused_allocation_faults_with_the_fault_string_once() {
    let mut worker = ScriptThread::start().unwrap();
    let error = worker
        .run_conformance(
            b"local t = table.create(100_000, 0)\nreturn #t\n",
            ConformanceCase::Value,
        )
        .expect_err("the host's limit refuses the 1.6 MB table");
    let text = error.to_string();
    assert!(
        text.contains("not enough memory"),
        "the fault names the refused allocation: {text}"
    );
    assert_eq!(
        text.matches("not enough memory").count(),
        1,
        "the memory fault's extended string starts with the fault string and is not appended twice: {text}"
    );
    worker.stop().unwrap();
}

/// A script's own runtime fault carries the engine's kind label and the
/// script's message: the extended fault string (the error object plus the
/// traceback) does not start with the label "runtime error", so the entry
/// appends it below the label (`Script.cpp` 505-527: a runtime fault's
/// string is the kind label, the extended string the error object and the
/// traceback). No pinned case produces a runtime fault on this host any
/// more — Table Clone OoM returns OK at its pinned limit, and Weak Table
/// OoM faults with the memory label, whose extended string starts with the
/// label and takes the entry's non-append branch — so the probe is a test
/// literal: a top-level `error` call with no `pcall` to catch it. Removing
/// the entry's append branch would drop the script's message from the text
/// and fail the assertion below; the OoM tests alone would not see it.
#[test]
fn a_script_fault_carries_the_label_and_the_message() {
    let mut worker = ScriptThread::start().unwrap();
    let error = worker
        .run_conformance(b"error(\"probe-message\")\n", ConformanceCase::Value)
        .expect_err("the chunk faults on its own error call");
    let text = error.to_string();
    assert!(
        text.contains("runtime error"),
        "the fault carries the engine's kind label: {text}"
    );
    assert!(
        text.contains("probe-message"),
        "the fault carries the script's own message through the appended extended string: {text}"
    );
    worker.stop().unwrap();
}

// The three review fixes below are regression tests for the pinned rule the
// cases above cannot show on their own: each pinned script that returns a
// result returns one `OK`, so none of them tells the first value from the
// last, and none reaches the result cap or the integer helper's conversion.
// The scripts are test literals; the pinned rule they prove is
// `tests/SLConformance.test.cpp` at the same pin: the compare reads
// `lua_tostring(L, -1)` (342-344), and `lua_test_integer` (138-145) is the
// helper the fix hardens.

/// The pinned check reads the last value on the resumed stack, so a chunk
/// that returns two values must record the last one, not the first.
#[test]
fn the_record_is_the_last_returned_value() {
    let mut worker = ScriptThread::start().unwrap();
    let run = worker
        .run_conformance(b"return \"OK\", \"NO\"\n", ConformanceCase::Value)
        .expect("the two-value chunk runs");
    assert_eq!(run.result, b"NO", "the first value must not win");
    let run = worker
        .run_conformance(b"return \"NO\", \"OK\"\n", ConformanceCase::Value)
        .expect("the reversed chunk runs");
    assert_eq!(run.result, b"OK", "the last value must win");
    worker.stop().unwrap();
}

/// The result cap is enforced before the host copy: an overlong last value
/// is refused through `script.conformance-result`, not copied and not cut.
/// The readout is part of the proof, not only the error text: the refusal
/// counter for the id moves by exactly one across this call's own refusal,
/// read under the series guard so no other test's refusal of the same id can
/// interleave. Removing the `refuse` in `run_conformance`, or reporting the
/// cap under another id, leaves the delta at zero and fails this test.
#[test]
fn an_overlong_result_is_refused_before_the_copy() {
    let _series = refusal_series()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let before = refuse_hits(SCRIPT_CONFORMANCE_RESULT);
    let mut worker = ScriptThread::start().unwrap();
    let error = worker
        .run_conformance(b"return string.rep(\"x\", 5000)\n", ConformanceCase::Value)
        .expect_err("the 5,000-byte result is past the 4,096-byte cap");
    let after = refuse_hits(SCRIPT_CONFORMANCE_RESULT);
    let text = error.to_string();
    assert!(
        text.contains("record cap"),
        "the refusal names the cap: {text}"
    );
    assert_eq!(
        after,
        before + 1,
        "this call's own refusal left exactly one readout on {SCRIPT_CONFORMANCE_RESULT}: \
         {before} -> {after}"
    );
    worker.stop().unwrap();
}

/// The integer helper refuses what the pin's straight `int64` cast leaves
/// undefined, and keeps the pinned result for representable inputs. Each
/// probe runs on its own, so a failure names the expression.
#[test]
fn the_integer_helper_refuses_unrepresentable_values() {
    // (expression, pcall succeeds)
    let probes: &[(&str, bool)] = &[
        ("integer(math.huge)", false),
        ("integer(-math.huge)", false),
        ("integer(0 / 0)", false),
        ("integer(9223372036854775808.0)", false),
        ("integer(42)", true),
        ("integer(-9223372036854775808.0)", true),
        ("integer(\"42\")", true),
    ];
    let mut worker = ScriptThread::start().unwrap();
    for (expr, want) in probes {
        let source = format!("return tostring(pcall(function() return {expr} end))\n");
        let run = worker
            .run_conformance(source.as_bytes(), ConformanceCase::Value)
            .unwrap_or_else(|error| panic!("probe {expr} did not run: {error}"));
        let want_bytes: &[u8] = if *want { b"true" } else { b"false" };
        assert_eq!(run.result, want_bytes, "probe {expr}");
    }
    // The helper's result keeps the exact 64-bit value. `tostring` on an
    // integer prints it exactly, so these rows prove the cast kept the
    // value: a cast through a double would print `LLONG_MAX` as
    // `9223372036854775808`. Integer arithmetic is a ServerLua extension
    // this host does not carry, so the checks do no arithmetic.
    let value_checks: &[(&str, &str)] = &[
        (
            "tostring(integer(\"9223372036854775807\"))",
            "9223372036854775807",
        ),
        (
            "tostring(integer(-9223372036854775808.0))",
            "-9223372036854775808",
        ),
        ("tostring(integer(42))", "42"),
        ("tostring(integer(\"-42\"))", "-42"),
    ];
    for (expr, want) in value_checks {
        let source = format!("return {expr}\n");
        let run = worker
            .run_conformance(source.as_bytes(), ConformanceCase::Value)
            .unwrap_or_else(|error| panic!("the value check {expr} did not run: {error}"));
        assert_eq!(run.result, want.as_bytes(), "the value check {expr}");
    }
    worker.stop().unwrap();
}

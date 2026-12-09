// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! P4.28a1, P4.28a2, P4.28a3 and P4.28a5: the conformance cases of the
//! Phase 4 plan's conformance paragraph, run as shipped on Ferroan's
//! `Executor` host through the shim.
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
//!
//! The four P4.28a2 cases (Integer bitwise operations, bit32.s32, llbase64
//! and llcompat, `tests/SLConformance.test.cpp` 951, 956, 1025 and 1030)
//! copy no C function: the scripts read only what the `Executor`'s
//! environment already opens — `bit32`, `buffer`, `lljson`, `llbase64`,
//! `ll` and `llcompat` (`Executor/src/Executor.cpp` kSafeLuaLibs and
//! `luaopen_ll`) — beside the `integer` helper the test-only part carries.
//!
//! The four P4.28a3 cases (dangerouslyexecuterequiredmodule, Fake require(),
//! SL Ares and Ares Scavenger, `tests/SLConformance.test.cpp` 1035, 1056,
//! 1061 and 1066) copy no C function either: `dangerouslyexecuterequiredmodule`
//! comes from the coroutine library the `Executor` opens, and `vector`,
//! `quaternion`, `uuid` and `lljson` are already there. The two the safe
//! subset withholds — `getfenv` and the global `ares` — the test-only part
//! re-opens with the engine's own `luaopen_base` and `luaopen_eris`, the
//! same pull `runConformance`'s `luaL_openlibs` makes, and the re-open keeps
//! the Executor's per-script `gcinfo` binding. The require case runs under
//! both values of `FFlag::LuauCoroutineFinally` the pinned suite runs it:
//! the engine's default here, and the flag's true value in
//! `conformance_coroutine_finally.rs`, its own test process. The with-breaks
//! companion of 1035 and the interrupt-count cases stay on P4.28b.

#![cfg(feature = "conformance")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use ferroan_diag::SCRIPT_CONFORMANCE_RESULT;
use ferroan_scripting::{ConformanceCase, ScriptThread};
use sha2::{Digest, Sha256};

/// The scripts the cases run, in the order the digest file lists them: the
/// four P4.28a1 cases, then the four P4.28a2 cases, then the four P4.28a3
/// cases, then the four P4.28a5 memory cases. `uuid.lua` and
/// `quaternion.lua` call the test-only `give_uuid` and `give_quaternion`; the
/// P4.28a2 and P4.28a3 cases and memory hygiene copy no C function; the two
/// OoM cases register `change_memcat`, and `ruleset_builder_collection.lua`
/// calls the registered `ruleset_apply` and `ruleset_serialize_rel`.
const SCRIPTS: [&str; 16] = [
    "uuid_table_keys.lua",
    "uuid.lua",
    "quaternion.lua",
    "slfunctions.lua",
    "integer_bitwise.lua",
    "bit32_s32.lua",
    "llbase64.lua",
    "llcompat.lua",
    "dangerouslyexecuterequiredmodule.lua",
    "fake_require.lua",
    "sl_ares.lua",
    "ares_scavenger.lua",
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
    assert!(
        run.passes(),
        "{name} did not return OK, recorded {:?}",
        run.value()
    );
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

// The four P4.28a2 cases below run the same host, on the values case's
// environment, which carries everything they read. They copy no C function:
// integer_bitwise.lua and bit32_s32.lua read `bit32` and the `integer`
// helper, llbase64.lua reads `buffer` and `llbase64`, and llcompat.lua reads
// `ll`, `llcompat` and `lljson` — all of which the Executor's environment
// opens (kSafeLuaLibs, luaopen_ll) beside the test-only `integer`.

/// Integer bitwise operations (tests/SLConformance.test.cpp 951).
#[test]
fn integer_bitwise_passes_with_ok() {
    runs_ok("integer_bitwise.lua", ConformanceCase::Value);
}

/// bit32.s32 (tests/SLConformance.test.cpp 956).
#[test]
fn bit32_s32_passes_with_ok() {
    runs_ok("bit32_s32.lua", ConformanceCase::Value);
}

/// llbase64 (tests/SLConformance.test.cpp 1025).
#[test]
fn llbase64_passes_with_ok() {
    runs_ok("llbase64.lua", ConformanceCase::Value);
}

/// llcompat (tests/SLConformance.test.cpp 1030).
#[test]
fn llcompat_passes_with_ok() {
    runs_ok("llcompat.lua", ConformanceCase::Value);
}

// The four P4.28a3 cases below run the same host. They copy no C function:
// dangerouslyexecuterequiredmodule is the coroutine library's own (lcorolib.cpp
// 556, opened by kSafeLuaLibs), and vector, quaternion, uuid and lljson come
// from the Executor's environment. The test-only part re-opens the base
// library, which restores the getfenv the Executor nils (Executor.cpp
// kGlobalsToRemove) while keeping the Executor's per-script gcinfo, and the
// ares library, whose kSafeLuaLibs entry is commented out — the pull
// runConformance's luaL_openlibs makes on the bare VM. The bare VM runs
// dangerouslyexecuterequiredmodule.lua under both values of
// FFlag::LuauCoroutineFinally (1038-1045); this suite runs the engine's
// default, the flag this build never sets (lapi.cpp 27), and
// conformance_coroutine_finally.rs runs the flag's true value in its own
// process, because the flag is a process-wide VM global and the suite runs
// its tests in parallel threads of one process. Its with-breaks companion
// (1048) stays on P4.28b.

/// dangerouslyexecuterequiredmodule (tests/SLConformance.test.cpp 1035).
#[test]
fn dangerouslyexecuterequiredmodule_passes_with_ok() {
    runs_ok(
        "dangerouslyexecuterequiredmodule.lua",
        ConformanceCase::Value,
    );
}

/// The control for the coroutine-finally configuration: this suite's process
/// runs the flag's default, and the VM opens the coroutine library with the
/// deprecated table when the flag is false (lcorolib.cpp 800-814), so the
/// table carries no `finally`. The dedicated process's probe asserts the
/// opposite; together the two probes prove the two checks run in the two
/// configurations the pinned suite's subcase pair names, and a check that
/// silently ran the wrong one goes red here.
#[test]
fn the_default_configuration_has_no_coroutine_finally() {
    let mut worker = ScriptThread::start().unwrap();
    let probe = worker
        .run_conformance(
            b"return tostring(type(coroutine.finally))\n",
            ConformanceCase::Value,
        )
        .expect("the coroutine table probe runs");
    assert_eq!(
        probe.value(),
        b"nil",
        "the default configuration must not carry the finally table"
    );
    worker.stop().unwrap();
}

/// Fake require() (tests/SLConformance.test.cpp 1056).
#[test]
fn fake_require_passes_with_ok() {
    runs_ok("fake_require.lua", ConformanceCase::Value);
}

/// SL Ares (tests/SLConformance.test.cpp 1061).
#[test]
fn sl_ares_passes_with_ok() {
    runs_ok("sl_ares.lua", ConformanceCase::Value);
}

/// Ares Scavenger (tests/SLConformance.test.cpp 1066).
#[test]
fn ares_scavenger_passes_with_ok() {
    runs_ok("ares_scavenger.lua", ConformanceCase::Value);
}

/// The host keeps the Executor's per-script `gcinfo` when it re-opens the
/// base library (the review's second finding). The Ares Scavenger walks the
/// globals and round-trips every function it finds, `g/gcinfo` included
/// (ares_scavenger.lua 69 and 146), so the binding the host carries is part
/// of what the case proves. The two functions are observably different: the
/// Executor's replacement reports the calling script's used memory in
/// fractional KiB (Executor.cpp 44-54 and 74-75 — the script's own objects
/// plus its charged bytecode, Script.cpp 1147-1161), while the base
/// library's VM-wide `luaB_gcinfo` reports the whole VM's GC count in whole
/// KiB (lbaselib.cpp 192-196). The review measured 2.38 KiB for the
/// per-script function on this host and 305 for the VM-wide one; this probe
/// is smaller than the scavenger, and the bound below sits between the two
/// measurements with room on both sides. A host that let the re-open's base
/// `gcinfo` replace the Executor's reports the whole VM and fails it.
#[test]
fn the_host_keeps_the_executors_per_script_gcinfo() {
    let mut worker = ScriptThread::start().unwrap();
    let run = worker
        .run_conformance(b"return gcinfo()\n", ConformanceCase::Value)
        .expect("the gcinfo probe runs");
    assert!(
        !run.value().is_empty(),
        "gcinfo() returned no value: the Executor's per-script function \
         reports the running script's memory, so an empty record means it \
         did not find one"
    );
    let text = std::str::from_utf8(run.value()).expect("the recorded value is utf-8");
    let kib: f64 = text.trim().parse().expect("gcinfo() returned a number");
    assert!(
        kib > 0.0,
        "gcinfo() reported {kib}, which is not the probe's used memory"
    );
    assert!(
        kib < 64.0,
        "gcinfo() reported {kib} KiB: the base library's VM-wide function \
         replaced the Executor's per-script one (the review measured 305 \
         KiB for the whole VM on this host)"
    );
    worker.stop().unwrap();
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
    assert!(
        run.passes(),
        "the script passes with its own OK, recorded {:?}",
        run.value()
    );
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

// The review fixes below are regression tests for the pinned rules the
// cases above cannot show on their own: each pinned script that returns a
// result returns one `OK`, so none of them tells the first value from the
// last, none reaches the result cap, none carries an embedded NUL, and none
// reaches the integer helper's conversion. The scripts are test literals;
// the pinned rules they prove are all in `tests/SLConformance.test.cpp` at
// the same pin: the compare reads `lua_tostring(L, -1)` as a C string
// (342-344), and `lua_test_integer` (138-145) is the helper the fix hardens.

/// The pinned check reads the last value on the resumed stack, so a chunk
/// that returns two values must record the last one, not the first.
#[test]
fn the_record_is_the_last_returned_value() {
    let mut worker = ScriptThread::start().unwrap();
    let run = worker
        .run_conformance(b"return \"OK\", \"NO\"\n", ConformanceCase::Value)
        .expect("the two-value chunk runs");
    assert_eq!(run.value(), b"NO", "the first value must not win");
    let run = worker
        .run_conformance(b"return \"NO\", \"OK\"\n", ConformanceCase::Value)
        .expect("the reversed chunk runs");
    assert_eq!(run.value(), b"OK", "the last value must win");
    assert!(run.passes(), "the last value is the verdict");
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
    let mut worker = ScriptThread::start().unwrap();
    refused_once(
        &mut worker,
        b"return string.rep(\"x\", 5000)\n",
        "the 5,000-byte result is past the 4,096-byte cap",
    );
    worker.stop().unwrap();
}

/// Runs `source`, which must be refused on `script.conformance-result`, and
/// asserts the refusal names the cap and moves that id's readout by exactly
/// one. The reads sit under the series guard, so no other test's refusal of
/// the same id can land between them; every test in this file that triggers
/// that refusal goes through here.
fn refused_once(worker: &mut ScriptThread, source: &[u8], why: &str) {
    let _series = refusal_series()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let before = refuse_hits(SCRIPT_CONFORMANCE_RESULT);
    let error = worker
        .run_conformance(source, ConformanceCase::Value)
        .expect_err(why);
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
}

/// The pinned compare builds its `std::string` from the `const char*` the VM
/// hands back, so it reads the value up to the first NUL byte. A last value
/// carrying an embedded NUL therefore passes on the bytes before it, while
/// the record keeps every byte.
#[test]
fn an_embedded_nul_compares_as_the_bytes_before_it() {
    let mut worker = ScriptThread::start().unwrap();
    let run = worker
        .run_conformance(
            b"return \"NO\", \"OK\" .. string.char(0) .. \"NO\"\n",
            ConformanceCase::Value,
        )
        .expect("the embedded-NUL chunk runs");
    // The record is the value the chunk returned, whole.
    assert_eq!(run.value(), b"OK\0NO", "the record keeps every byte");
    // The pinned compare reads it up to the NUL, so the case passes.
    assert!(run.passes(), "the pinned compare reads up to the first NUL");
    // The bytes after the NUL take no part in the verdict.
    assert!(!run.matches(b"NO"), "the bytes past the NUL do not win");
    // The same shape the wrong way round fails, which is what makes the pass
    // above a real compare and not a truncation that always wins.
    let reversed = worker
        .run_conformance(
            b"return \"NO\", \"NO\" .. string.char(0) .. \"OK\"\n",
            ConformanceCase::Value,
        )
        .expect("the reversed chunk runs");
    assert!(!reversed.passes(), "the reversed chunk must not pass");
    // A NUL at the front reads as nothing at all.
    let leading = worker
        .run_conformance(b"return string.char(0) .. \"OK\"\n", ConformanceCase::Value)
        .expect("the leading-NUL chunk runs");
    assert_eq!(leading.value(), b"\0OK", "the record keeps the leading NUL");
    assert!(!leading.passes(), "a leading NUL reads as nothing");
    assert!(
        leading.matches(b""),
        "a leading NUL reads as the empty string"
    );
    // A value with no NUL compares whole, as the pinned cases that return a
    // plain `OK` do.
    let plain = worker
        .run_conformance(b"return \"OK\"\n", ConformanceCase::Value)
        .expect("the plain chunk runs");
    assert!(plain.passes(), "a plain value compares whole");
    worker.stop().unwrap();
}

/// The cap bounds the full value, not the bytes the pinned compare reads: a
/// value whose prefix is short and whose whole length is past the cap is
/// still refused before the copy, with its readout.
#[test]
fn the_cap_still_bounds_the_full_value() {
    let mut worker = ScriptThread::start().unwrap();
    refused_once(
        &mut worker,
        b"return \"OK\" .. string.char(0) .. string.rep(\"x\", 5000)\n",
        "the 5,004-byte value is past the 4,096-byte cap",
    );
    worker.stop().unwrap();
}

/// The cap boundary itself: a 4,096-byte value is at the cap and is recorded
/// whole with no refusal, and one byte more is refused before the copy with
/// exactly one readout.
#[test]
fn the_cap_boundary_accepts_4096_and_refuses_4097() {
    let mut worker = ScriptThread::start().unwrap();
    {
        let _series = refusal_series()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let before = refuse_hits(SCRIPT_CONFORMANCE_RESULT);
        let at = worker
            .run_conformance(b"return string.rep(\"x\", 4096)\n", ConformanceCase::Value)
            .expect("the 4,096-byte result is at the cap, not past it");
        let after = refuse_hits(SCRIPT_CONFORMANCE_RESULT);
        assert_eq!(at.value().len(), 4096, "the cap holds a 4,096-byte result");
        assert!(
            at.value().iter().all(|byte| *byte == b'x'),
            "the record is the whole 4,096 bytes"
        );
        assert_eq!(after, before, "a value at the cap is not refused");
    }
    refused_once(
        &mut worker,
        b"return string.rep(\"x\", 4097)\n",
        "the 4,097-byte result is past the 4,096-byte cap",
    );
    worker.stop().unwrap();
}

/// The pinned suite requires a returned value (`REQUIRE(lua_gettop(L))`,
/// 342) that is a string or a number (`REQUIRE(lua_isstring(L, -1))`, 343)
/// before it compares. A chunk that returns nothing, or whose last value is
/// a table, a boolean or nil, fails the case; a number is converted the way
/// `lua_tolstring` converts it and compared as that text.
#[test]
fn a_missing_or_non_string_last_value_fails() {
    let mut worker = ScriptThread::start().unwrap();
    for source in [
        &b"return\n"[..],
        b"local x = 1\n",
        b"return \"OK\", {}\n",
        b"return \"OK\", true\n",
        b"return \"OK\", nil\n",
    ] {
        let run = worker
            .run_conformance(source, ConformanceCase::Value)
            .unwrap_or_else(|error| {
                panic!("{} did not run: {error}", String::from_utf8_lossy(source))
            });
        assert_eq!(run.value(), b"", "{}", String::from_utf8_lossy(source));
        assert!(!run.passes(), "{}", String::from_utf8_lossy(source));
    }
    let number = worker
        .run_conformance(b"return \"OK\", 42\n", ConformanceCase::Value)
        .expect("the number chunk runs");
    assert_eq!(number.value(), b"42", "a number reads as its text");
    assert!(!number.passes(), "a number never reads as OK");
    worker.stop().unwrap();
}

/// The pinned verdict, row for row. Each row is a chunk, the bytes the pinned
/// VM leaves as its last value (`None` where `REQUIRE(lua_gettop)` or
/// `REQUIRE(lua_isstring)` fails first), and whether lines 342-344 pass it.
/// The rows are the output of a probe that resumes each chunk on the pinned
/// SLua VM at `a02d459a` and applies those three lines verbatim
/// (docs/found/Q288.md, "Third review round"); Ferroan's host must record the
/// same bytes and give the same verdict.
#[test]
fn the_verdict_matches_the_pinned_vm_row_for_row() {
    type Row = (&'static [u8], Option<&'static [u8]>, bool);
    let rows: &[Row] = &[
        (
            b"return \"NO\", \"OK\" .. string.char(0) .. \"NO\"\n",
            Some(b"OK\0NO"),
            true,
        ),
        (
            b"return \"NO\", \"NO\" .. string.char(0) .. \"OK\"\n",
            Some(b"NO\0OK"),
            false,
        ),
        (b"return string.char(0) .. \"OK\"\n", Some(b"\0OK"), false),
        (b"return \"OK\"\n", Some(b"OK"), true),
        (b"return \"NO\", \"OK\"\n", Some(b"OK"), true),
        (b"return \"OK\", \"NO\"\n", Some(b"NO"), false),
        (b"return\n", None, false),
        (b"local x = 1\n", None, false),
        (b"return \"OK\", {}\n", None, false),
        (b"return \"OK\", true\n", None, false),
        (b"return \"OK\", nil\n", None, false),
        (b"return \"OK\", 42\n", Some(b"42"), false),
    ];
    let mut worker = ScriptThread::start().unwrap();
    for (source, bytes, pass) in rows {
        let label = String::from_utf8_lossy(source);
        let run = worker
            .run_conformance(source, ConformanceCase::Value)
            .unwrap_or_else(|error| panic!("{label} did not run: {error}"));
        assert_eq!(run.value(), bytes.unwrap_or(b""), "record of {label}");
        assert_eq!(run.passes(), *pass, "verdict of {label}");
    }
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
        assert_eq!(run.value(), want_bytes, "probe {expr}");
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
        assert_eq!(run.value(), want.as_bytes(), "the value check {expr}");
    }
    worker.stop().unwrap();
}

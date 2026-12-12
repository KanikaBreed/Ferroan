// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! P4.28a1, P4.28a2, P4.28a3, P4.28a4 and P4.28a5: the conformance cases of
//! the Phase 4 plan's conformance paragraph, run as shipped on Ferroan's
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
//! the pin ships. The pass of every case but Weak Table OoM is the script's
//! `OK`, which `tests/SLConformance.test.cpp` at that pin requires of the
//! bare VM — Table Clone OoM's `OK` at its pinned 200-byte limit is the
//! refused clone the script's own `pcall` catches, the bare VM's result at
//! that limit; Weak Table OoM's pass is the `not enough memory` fault its
//! pinned 48,000-byte limit produces on this host, the regime the
//! engine-default flags leave it in. The host is not that bare VM: the
//! shim's test-only part registers `integer`, `collectgarbage`, `give_uuid`
//! and `give_quaternion` for every case, plus the registrations the
//! P4.28a4 and P4.28a5 cases add, the environment carries the constant
//! globals and the `luaopen_ll` testing helpers, and `LLEvents` and
//! `LLTimers` stay with the `Executor`.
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
//!
//! The five P4.28a4 cases (LLEvents, LLTimers, Lyieldable, llprim and
//! llparticle, `tests/SLConformance.test.cpp` 1076, 1097, 1740, 1155 and
//! 1836) each carry the registrations their pinned setup makes, through the
//! test-only part of the shim under the MIT notice from `slua`: the
//! `breaker` global, the event registration callback that refuses
//! "disallowed", the `AdjustDamage` and `SetLinkPrimitiveParamsFast` stubs,
//! the `setclock`, `getclock` and `get_last_interval` globals with the timer
//! clock and callback, the yieldable closures, and `serialize_particles`.
//! The `LLEvents` and `LLTimers` cases also re-open the sl library with the
//! engine's own public `luaopen_sl` and its `expose_internal_funcs` flag
//! true — the pull `runConformance` makes at 245 — which is what exposes
//! `_handleEvent` and `_tick` the scripts call; the `Executor`'s `openVM`
//! opens the library with the flag false. The interrupt-between-handlers
//! case (1161) and `LyieldableCheck` (1774) stay on P4.28b: the first drives
//! the run through the bare VM's yield hook, and the second replaces
//! `lua_callbacks(L)->interrupt` (1812), which on the `Executor` is
//! `Script::interruptHandler` (`Script.cpp` 177). The `llparticle` setup's
//! `REQUIRE(isfixed(...))` (1859) reads VM internals and is not copied.
//!
//! The four P4.28a5 cases (Memory hygiene, Table Clone OoM, Weak Table OoM
//! and ruleset_builder_collection, `tests/SLConformance.test.cpp` 1823, 1209,
//! 1245 and 1870) carry what their pinned setups register and nothing else:
//! memory hygiene runs the values environment as it stands, the ruleset case
//! interns the descriptor names and registers `ruleset_apply` and
//! `ruleset_serialize_rel`, and the two OoM cases add `change_memcat`. The
//! two OoM cases run at the memory limits their pinned setups charged (1213
//! and 1251: 200 and 48,000 bytes) rather than at the host's 512 KiB corpus
//! bound, and neither that bound's initial charge nor its readout applies to
//! them: the refusal lands on the allocating growth as the engine's own
//! memory error, which is the case's recorded result.

#![cfg(feature = "conformance")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use ferroan_diag::{
    SCRIPT_CONFORMANCE_MEMORY_BYTES, SCRIPT_CONFORMANCE_NAME, SCRIPT_CONFORMANCE_RECURSION_DEPTH,
    SCRIPT_CONFORMANCE_RESULT, SCRIPT_CONFORMANCE_RUN_MILLISECONDS,
};
use ferroan_scripting::{ConformanceCase, ScriptThread};
use sha2::{Digest, Sha256};

/// The scripts the conformance cases run, in the order the digest file lists
/// them: the four P4.28a1 cases, then the four P4.28a2 cases, then the four
/// P4.28a3 cases, then the five P4.28a4 cases in the order the pinned suite
/// lists them (1076, 1097, 1155, 1740 and 1836), then the four P4.28a5
/// memory cases. `uuid.lua` and `quaternion.lua` call the test-only
/// `give_uuid` and `give_quaternion`; the P4.28a2 and P4.28a3 cases and
/// memory hygiene copy no C function; the five P4.28a4 cases and
/// `ruleset_builder_collection.lua` carry the registrations their
/// `ConformanceCase` adds, and the two OoM cases register `change_memcat`.
const SCRIPTS: [&str; 21] = [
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
    "llevents.lua",
    "lltimers.lua",
    "llprim.lua",
    "lyieldable.luau",
    "llprim_particle.lua",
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
        .run_conformance(&script, name, case)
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

/// Serializes the conformance readout windows in this file. The counters are
/// process-wide, so every test that asserts a delta on a
/// `ferroan_limit_hits_total` row holds this guard across its own
/// `before`/`after` reads: no other test's increment can land between them,
/// and the delta a test asserts belongs to its call alone. One guard covers
/// every id, so no window is crossed by a refusal of another id either.
/// Poison is not carried forward, so one failed test does not blind the next
/// window.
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

// The four P4.28a2 cases below run the same host. They copy no C function:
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
            "coroutine_finally_probe.lua",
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

// The five P4.28a4 cases below run the same host with the registrations
// their pinned setups make, through the test-only part of the shim under the
// MIT notice from `slua`. The `LLEvents` and `LLTimers` cases re-open the sl
// library with the engine's public `luaopen_sl` and the `expose_internal_funcs`
// flag true, the pull `runConformance` makes at 245: that is what exposes
// `_handleEvent` and `_tick`, which the `Executor`'s `openVM` (102, flag
// false) withholds. The interrupt-between-handlers case (1161) and
// `LyieldableCheck` (1774) stay on P4.28b.

/// LLEvents (tests/SLConformance.test.cpp 1076).
#[test]
fn llevents_passes_with_ok() {
    runs_ok("llevents.lua", ConformanceCase::LLEvents);
}

/// LLTimers (tests/SLConformance.test.cpp 1097).
#[test]
fn lltimers_passes_with_ok() {
    runs_ok("lltimers.lua", ConformanceCase::LLTimers);
}

/// llprim (tests/SLConformance.test.cpp 1155).
#[test]
fn llprim_passes_with_ok() {
    runs_ok("llprim.lua", ConformanceCase::Llprim);
}

/// Lyieldable (tests/SLConformance.test.cpp 1740).
#[test]
fn lyieldable_passes_with_ok() {
    runs_ok("lyieldable.luau", ConformanceCase::Lyieldable);
}

/// llparticle (tests/SLConformance.test.cpp 1836). Its setup's
/// `REQUIRE(isfixed(gcvalue(luaA_toobject(...))))` (1859) reads VM internals
/// and is not copied, as the row says; the script's own assertions are the
/// check.
#[test]
fn llparticle_passes_with_ok() {
    runs_ok("llprim_particle.lua", ConformanceCase::Llparticle);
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
        .run_conformance(
            b"return gcinfo()\n",
            "gcinfo_probe.lua",
            ConformanceCase::Value,
        )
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
// ruleset_builder_collection expect `OK` at the host's corpus limit (the
// bare VM ran both with no limit). The two OoM cases run at the limits their
// pinned setups charged (`SLConformance.test.cpp` 1213, 1251), not at it:
// Table Clone OoM's clone is refused at 200 bytes and the script's `pcall`
// catches the refusal, so its `OK` is the bare VM's own result and the
// refusal's evidence; Weak Table OoM's second fill is refused at 48000 with
// nothing to catch it — the engine-default flags leave the pinned
// `SLuaEagerWeakClear` (1247) off, and the script's own comment names the
// regime ("Before eager weak clearing this OOMs on the second fill") — so it
// faults with the engine's memory label. A fault's text is the script's own
// error object, which tells that fault apart from a registration the run
// never reached: without `change_memcat` the OoM cases would fault on a nil
// global call, and without the ruleset registrations the collection case
// would fault the same way instead of returning OK.

/// Memory hygiene (tests/SLConformance.test.cpp 1823). Its pinned setup
/// registers nothing, so the case runs the values environment as it stands.
#[test]
fn memory_hygiene_passes_with_ok() {
    runs_ok("memory_hygiene.lua", ConformanceCase::MemoryHygiene);
}

/// ruleset_builder_collection (tests/SLConformance.test.cpp 1870): the
/// interned and fixed descriptor names (1886) and the two registered
/// functions (1892-1897 and 1900-1905).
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
/// `Script.cpp` 981-1040), the script's `pcall` catches the `LUA_ERRMEM`,
/// `assert(not pcall(table.clone, foo))` holds at line 5, and the chunk
/// returns "OK" — the bare VM's own result at that limit. The `OK` is the
/// refusal's evidence: a host that refused nothing (the raised 512 KiB corpus
/// limit) would let the clone succeed, fail the script's own assert at line
/// 5, and fault instead.
#[test]
fn table_clone_oom_passes_with_ok_at_its_pinned_limit() {
    let script = pinned_script("table_clone_oom.lua");
    let mut worker = ScriptThread::start().unwrap();
    let run = worker
        .run_conformance(
            &script,
            "table_clone_oom.lua",
            ConformanceCase::TableCloneOom,
        )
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
/// names. The text is the fault's own, `not enough memory`: a `LUA_ERRMEM`
/// error object is the engine's pinned label (`luaD_seterrorobj`'s
/// `LUA_ERRMEM` case, `ldo.cpp` 409-413, the literal at `ldebug.h` 13), not
/// the script's assert. A host at the raised 512 KiB
/// limit would refuse nothing, clear nothing, and stop at the script's
/// line-22 assert instead.
#[test]
fn weak_table_oom_faults_with_not_enough_memory() {
    let script = pinned_script("weak_table_oom.lua");
    let mut worker = ScriptThread::start().unwrap();
    let error = worker
        .run_conformance(&script, "weak_table_oom.lua", ConformanceCase::WeakTableOom)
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

/// A script's own fault reaches the caller as the script's error object: the
/// entry writes the value off the faulted thread (`LUA_ERRRUN`'s object is
/// the raised value, `ldo.cpp` 419-425) and only falls back to "Unknown
/// error" when there is none, so the message tells which line or which
/// missing registration stopped the run. No pinned case faults on a runtime
/// error here — Table Clone OoM returns OK at its pinned limit and Weak Table
/// OoM faults with the memory label, whose object is the engine's own — so
/// the probe is a test literal: a top-level `error` call with no `pcall` to
/// catch it. Removing the error-object write would leave "Unknown error" and
/// fail the assertion below; the OoM tests alone would not see it.
#[test]
fn a_script_fault_carries_the_scripts_own_message() {
    let mut worker = ScriptThread::start().unwrap();
    let error = worker
        .run_conformance(
            b"error(\"probe-message\")\n",
            "fault-probe.lua",
            ConformanceCase::Value,
        )
        .expect_err("the chunk faults on its own error call");
    let text = error.to_string();
    assert!(
        text.contains("probe-message"),
        "the fault carries the script's own message: {text}"
    );
    assert!(
        !text.contains("Unknown error"),
        "the fault is the script's message, not the entry's fallback: {text}"
    );
    worker.stop().unwrap();
}

// The fixes below are regression tests the pinned cases above cannot show on
// their own: each pinned script that returns a result returns one `OK`, so
// none of them tells the first value from the last, and none reaches the
// result cap, the name cap, the run bound, the memory bound or the integer
// helper's conversion.
// The scripts are test literals. `the_record_is_the_last_returned_value` and
// `the_integer_helper_refuses_unrepresentable_values` prove pinned rules —
// `tests/SLConformance.test.cpp` at the same pin: the compare reads
// `lua_tostring(L, -1)` (342-344), and `lua_test_integer` (138-145) is the
// helper the fix hardens. The bound tests prove Ferroan's own bounds
// (`script.conformance-result` from P4.28a1, `script.conformance-name`,
// `script.conformance-run-milliseconds` and `script.conformance-memory-bytes`
// from the P4.28a4 review fixes), which the bare VM does not have, and the
// third re-review's tests prove the memory bound's initial charge and the
// yieldable helpers' checked arithmetic.

/// The pinned check reads the last value on the resumed stack, so a chunk
/// that returns two values must record the last one, not the first.
#[test]
fn the_record_is_the_last_returned_value() {
    let mut worker = ScriptThread::start().unwrap();
    let run = worker
        .run_conformance(
            b"return \"OK\", \"NO\"\n",
            "record.lua",
            ConformanceCase::Value,
        )
        .expect("the two-value chunk runs");
    assert_eq!(run.value(), b"NO", "the first value must not win");
    let run = worker
        .run_conformance(
            b"return \"NO\", \"OK\"\n",
            "record.lua",
            ConformanceCase::Value,
        )
        .expect("the reversed chunk runs");
    assert_eq!(run.value(), b"OK", "the last value must win");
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
        .run_conformance(
            b"return string.rep(\"x\", 5000)\n",
            "overlong.lua",
            ConformanceCase::Value,
        )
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

/// The name cap is enforced before the call: an overlong name is refused on
/// `script.conformance-name`, and the source is not read (P4.28a4). Since the
/// re-review round the refusal fires at the ownership boundary — before the
/// queued command copies the name — so a refused caller keeps no copy of an
/// overlong name. The readout is part of the proof, not only the message
/// (P4.28a4 fix-check self-review): across this test the id's refusal
/// counter moves by exactly one — the overlong refusal's, read under the
/// series guard. The NUL and empty names are refused by the shim's
/// validation branch, which reports the problem as a fault text rather than
/// a bound hit, and leave no readout — the LIMITS row puts the readout on
/// the length case ("the observed value is the name's byte length").
#[test]
fn an_overlong_name_is_refused_before_the_call() {
    let _series = refusal_series()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let before = refuse_hits(SCRIPT_CONFORMANCE_NAME);
    let mut worker = ScriptThread::start().unwrap();
    let long_name = "n".repeat(257);
    let error = worker
        .run_conformance(b"return \"OK\"\n", &long_name, ConformanceCase::Value)
        .expect_err("the 257-byte name is past the 256-byte cap");
    let text = error.to_string();
    assert!(
        text.contains("name is too long"),
        "the refusal names the cap: {text}"
    );
    // A NUL inside the name is refused too, by the shim, without reading the
    // source.
    let error = worker
        .run_conformance(b"return \"OK\"\n", "nul\0byte.lua", ConformanceCase::Value)
        .expect_err("the NUL-bearing name is invalid");
    assert!(
        error.to_string().contains("name is invalid"),
        "the refusal names the problem: {error}"
    );
    // An empty name is refused the same way, by the shim's zero-length
    // branch, without reading the source (P4.28a4 re-review: the branch the
    // shim documents needs its own case).
    let error = worker
        .run_conformance(b"return \"OK\"\n", "", ConformanceCase::Value)
        .expect_err("the empty name is invalid");
    assert!(
        error.to_string().contains("name is invalid"),
        "the refusal names the problem: {error}"
    );
    let after = refuse_hits(SCRIPT_CONFORMANCE_NAME);
    assert_eq!(
        after,
        before + 1,
        "exactly one readout on {SCRIPT_CONFORMANCE_NAME} across the three \
         refusals — the overlong name's own: {before} -> {after}"
    );
    worker.stop().unwrap();
}

/// The run bound is enforced from inside the resume (P4.28a4 review fix): a
/// script that neither completes, breaks nor yields is cut at the next
/// safepoint past the deadline instead of spinning the caller, and the
/// refusal names the bound (`script.conformance-run-milliseconds`). The
/// bound is eight seconds — the windowed host's worst case, eight one-second
/// windows — so this test takes that long; the loop back edge is the VM's
/// own interrupt safepoint (`Bytecode.h`: JUMPBACK is "used as a safepoint
/// to be able to interrupt while/repeat loops"). The follow-up run proves
/// the script thread and a fresh VM survive the cutoff. The readout is part
/// of the proof, not only the message (P4.28a4 fix-check self-review): the
/// id's refusal counter moves by exactly one across this test's own cutoff,
/// read under the series guard.
#[test]
fn a_nonterminating_script_is_cut_off_on_its_bound() {
    let _series = refusal_series()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let before = refuse_hits(SCRIPT_CONFORMANCE_RUN_MILLISECONDS);
    let mut worker = ScriptThread::start().unwrap();
    let started = std::time::Instant::now();
    let error = worker
        .run_conformance(b"while true do end\n", "spin.lua", ConformanceCase::Value)
        .expect_err("the spinning script must not finish");
    let text = error.to_string();
    assert!(
        text.contains("time bound"),
        "the refusal names the bound: {text}"
    );
    let hits = refuse_hits(SCRIPT_CONFORMANCE_RUN_MILLISECONDS);
    assert_eq!(
        hits,
        before + 1,
        "this cutoff left exactly one readout on {SCRIPT_CONFORMANCE_RUN_MILLISECONDS}: \
         {before} -> {hits}"
    );
    let elapsed = started.elapsed();
    assert!(
        elapsed >= std::time::Duration::from_secs(8),
        "the cutoff honored the bound: {elapsed:?}"
    );
    assert!(
        elapsed < std::time::Duration::from_secs(60),
        "the cutoff fired: {elapsed:?}"
    );
    let run = worker
        .run_conformance(b"return \"OK\"\n", "after.lua", ConformanceCase::Value)
        .expect("the thread runs after the cutoff");
    assert_eq!(run.value(), b"OK");
    worker.stop().unwrap();
}

/// The memory bound is enforced from inside the resume (P4.28a4 re-review):
/// `docs/found/Q291.md`'s own probe — about 3 MiB retained, six times the
/// 512 KiB bound — is refused at the allocating growth instead of completing,
/// and the refusal names the bound (`script.conformance-memory-bytes`). A
/// single allocation larger than the whole limit is refused without a walk,
/// and a script that catches the engine's memory error and completes still
/// leaves the readout: a limit hit always leaves one. The refusal comes from
/// the allocation callback, not the wall-time bound, so it beats the bound's
/// eight seconds; the follow-up run proves the script thread and a fresh VM
/// survive the refusal. The readout is part of the proof, not only the
/// message (P4.28a4 fix-check self-review): the id's refusal counter moves by
/// exactly one per refusal — the retention, the single huge allocation and
/// the caught breach — read under the series guard.
#[test]
fn a_retaining_script_is_refused_on_its_memory_bound() {
    let _series = refusal_series()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let before = refuse_hits(SCRIPT_CONFORMANCE_MEMORY_BYTES);
    let mut worker = ScriptThread::start().unwrap();
    let started = std::time::Instant::now();
    let error = worker
        .run_conformance(
            b"local t = {}\nfor i = 1, 40000 do t[i] = {} end\nreturn \"OK\"\n",
            "retain.lua",
            ConformanceCase::Value,
        )
        .expect_err("the retained heap is past the 512 KiB bound");
    let text = error.to_string();
    assert!(
        text.contains("memory bound"),
        "the refusal names the bound: {text}"
    );
    let hits = refuse_hits(SCRIPT_CONFORMANCE_MEMORY_BYTES);
    assert_eq!(
        hits,
        before + 1,
        "the retention refusal left exactly one readout on \
         {SCRIPT_CONFORMANCE_MEMORY_BYTES}: {before} -> {hits}"
    );
    let elapsed = started.elapsed();
    assert!(
        elapsed < std::time::Duration::from_secs(8),
        "the refusal came from the allocation callback, not the time bound: {elapsed:?}"
    );
    // One allocation larger than the whole limit: refused at the allocation,
    // with no walk to anchor.
    let error = worker
        .run_conformance(
            b"return string.rep(\"x\", 600000)\n",
            "huge.lua",
            ConformanceCase::Value,
        )
        .expect_err("the single 600,000-byte allocation is past the 512 KiB bound");
    assert!(
        error.to_string().contains("memory bound"),
        "the refusal names the bound: {error}"
    );
    let hits = refuse_hits(SCRIPT_CONFORMANCE_MEMORY_BYTES);
    assert_eq!(
        hits,
        before + 2,
        "the single-allocation refusal left its own readout: {before} -> {hits}"
    );
    // The caught breach still reports: the script completes with OK, and the
    // bound was still hit.
    let error = worker
        .run_conformance(
            b"pcall(function() local t = {} for i = 1, 40000 do t[i] = {} end end)\nreturn \"OK\"\n",
            "caught.lua",
            ConformanceCase::Value,
        )
        .expect_err("the caught breach still leaves the readout");
    assert!(
        error.to_string().contains("memory bound"),
        "the refusal names the bound: {error}"
    );
    let hits = refuse_hits(SCRIPT_CONFORMANCE_MEMORY_BYTES);
    assert_eq!(
        hits,
        before + 3,
        "the caught breach still left a readout: {before} -> {hits}"
    );
    let run = worker
        .run_conformance(b"return \"OK\"\n", "after.lua", ConformanceCase::Value)
        .expect("the thread runs after the refusals");
    assert_eq!(run.value(), b"OK");
    worker.stop().unwrap();
}

/// The memory bound is checked before the first resume (P4.28a4 third
/// re-review): the review's own scenario — a script with a live 560,000-byte
/// string literal, whose charged bytecode and retained heap already sit
/// above the 512 KiB bound, and which allocates nothing during the run —
/// completed `OK` under the allocation callback alone, because the engine
/// anchors its accounting on the first allocation inside a scope (Script.cpp
/// 1008-1035). The guard now measures the initial charge when it arms, and
/// the run is refused on `script.conformance-memory-bytes` without resuming;
/// the refusal beats the time bound, and the thread runs after. The readout
/// is part of the proof, not only the message (P4.28a4 fix-check
/// self-review): the id's refusal counter moves by exactly one across this
/// test's own initial-charge refusal, read under the series guard.
#[test]
fn a_script_above_the_memory_bound_before_resuming_is_refused() {
    let _series = refusal_series()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let before = refuse_hits(SCRIPT_CONFORMANCE_MEMORY_BYTES);
    let mut worker = ScriptThread::start().unwrap();
    // The review's probe: a live string literal in the chunk's constants.
    // The literal must be used — the compiler drops an unused local's
    // constant, and a dropped literal is charged nowhere — and the use must
    // not allocate: `type` is a runtime call the compiler cannot fold, and
    // it passes the existing constant through without copying it. The
    // script then allocates nothing during the run, so only the initial
    // charge can catch it.
    let literal = "x".repeat(560_000);
    let source =
        format!("local s = \"{literal}\"\nreturn type(s) == \"string\" and \"OK\" or \"BAD\"\n");
    let started = std::time::Instant::now();
    let error = worker
        .run_conformance(source.as_bytes(), "literal.lua", ConformanceCase::Value)
        .expect_err("the initial charge is past the 512 KiB bound");
    let text = error.to_string();
    assert!(
        text.contains("memory bound"),
        "the refusal names the bound: {text}"
    );
    let hits = refuse_hits(SCRIPT_CONFORMANCE_MEMORY_BYTES);
    assert_eq!(
        hits,
        before + 1,
        "the initial-charge refusal left exactly one readout on \
         {SCRIPT_CONFORMANCE_MEMORY_BYTES}: {before} -> {hits}"
    );
    let elapsed = started.elapsed();
    assert!(
        elapsed < std::time::Duration::from_secs(8),
        "the refusal came from the initial charge, not the time bound: {elapsed:?}"
    );
    let run = worker
        .run_conformance(b"return \"OK\"\n", "after.lua", ConformanceCase::Value)
        .expect("the thread runs after the refusal");
    assert_eq!(run.value(), b"OK");
    worker.stop().unwrap();
}

/// The copied yieldable helpers refuse arithmetic the pinned test code
/// leaves undefined (P4.28a4 third re-review): `lua_Integer` is `int` at
/// this pin (`lua.h` 188), so the pin's plain `+=` on the accumulator and
/// `start + count` on the chained helper's range end are undefined behavior
/// once a script value leaves the int32 range. The port keeps the pinned
/// shape and refuses an unrepresentable value as a script error instead.
/// Each probe runs on its own, so a failure names the expression; the last
/// probe proves the in-range path still returns the pinned sum.
#[test]
fn the_yieldable_helpers_refuse_unrepresentable_arithmetic() {
    let mut worker = ScriptThread::start().unwrap();
    // (source, the error text the refusal must carry)
    let probes: &[(&str, &str)] = &[
        // test_yieldable_sum: 2^30 + 2^30 leaves the int32 accumulator.
        (
            "return yieldable_sum(function() return 1073741824 end, 2)",
            "yieldable sum overflowed 32 bits",
        ),
        // test_yieldable_inner: the parent's pre-call banks 2^30, and the
        // helper's first accumulation leaves the range with it.
        (
            "return yieldable_chained(function() return 1073741824 end, 1, 3)",
            "yieldable sum overflowed 32 bits",
        ),
        // test_yieldable_recursive: the same accumulation down the
        // recursion.
        (
            "return yieldable_recursive(function() return 1073741824 end, 3)",
            "yieldable sum overflowed 32 bits",
        ),
        // The helper's range end: start + count leaves the int32 range
        // before the first iteration.
        (
            "return yieldable_chained(function(i) return i end, 2000000000, 2000000000)",
            "yieldable range end overflowed 32 bits",
        ),
    ];
    for (source, want) in probes {
        let error = worker
            .run_conformance(source.as_bytes(), "arith.lua", ConformanceCase::Lyieldable)
            .expect_err("the unrepresentable value must be refused");
        let text = error.to_string();
        assert!(
            text.contains(want),
            "probe {source}: the refusal names the overflow: {text}"
        );
    }
    // The pinned path still passes: the same helper with in-range values
    // returns the pinned sum (the case script's own first assertion,
    // lyieldable.luau 4).
    let run = worker
        .run_conformance(
            b"return tostring(yieldable_sum(function(i) return i end, 5))\n",
            "arith.lua",
            ConformanceCase::Lyieldable,
        )
        .expect("the in-range sum runs");
    assert_eq!(run.value(), b"15");
    worker.stop().unwrap();
}

/// The recursive yieldable helper's depth bound (P4.28a4 third re-review
/// self-review): the copied helper recurses once per unit of its count —
/// a direct C++ call whose frame chain the wall-time bound cannot cut,
/// because the deadline hook fires at VM safepoints and the frames between
/// resumes are C++ — and a script passing a large count would drive the
/// script thread's stack to a fault, a process abort rather than a reported
/// limit. The bound refuses a count past 1,024 before the first descent, on
/// `script.conformance-recursion-depth`; the corpus's deepest recursion is
/// 10, a hundredfold under the bound. The in-range path still returns the
/// pinned sum, and the follow-up run proves the thread survives. The
/// readout is part of the proof, not only the message (P4.28a4 fix-check
/// self-review): the id's refusal counter moves by exactly one per refusal —
/// the past-bound count and the caught hit — read under the series guard,
/// and stays put across the in-range run.
#[test]
fn the_recursive_yieldable_refuses_past_its_depth_bound() {
    let _series = refusal_series()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let before = refuse_hits(SCRIPT_CONFORMANCE_RECURSION_DEPTH);
    let mut worker = ScriptThread::start().unwrap();
    let error = worker
        .run_conformance(
            b"return yieldable_recursive(function(i) return i end, 2000)\n",
            "depth.lua",
            ConformanceCase::Lyieldable,
        )
        .expect_err("the 2,000-deep recursion is past the 1,024-frame bound");
    let text = error.to_string();
    assert!(
        text.contains("depth bound"),
        "the refusal names the bound: {text}"
    );
    let hits = refuse_hits(SCRIPT_CONFORMANCE_RECURSION_DEPTH);
    assert_eq!(
        hits,
        before + 1,
        "the past-bound count left exactly one readout on \
         {SCRIPT_CONFORMANCE_RECURSION_DEPTH}: {before} -> {hits}"
    );
    // A caught hit still reports: the script completes with OK, and the
    // bound was still hit.
    let error = worker
        .run_conformance(
            b"pcall(function() yieldable_recursive(function(i) return i end, 2000) end)\nreturn \"OK\"\n",
            "depth.lua",
            ConformanceCase::Lyieldable,
        )
        .expect_err("the caught depth hit still leaves the readout");
    assert!(
        error.to_string().contains("depth bound"),
        "the refusal names the bound: {error}"
    );
    let hits = refuse_hits(SCRIPT_CONFORMANCE_RECURSION_DEPTH);
    assert_eq!(
        hits,
        before + 2,
        "the caught depth hit still left a readout: {before} -> {hits}"
    );
    // The pinned path still passes: the corpus's own depth, 10.
    let run = worker
        .run_conformance(
            b"return tostring(yieldable_recursive(function(i) return i end, 10))\n",
            "depth.lua",
            ConformanceCase::Lyieldable,
        )
        .expect("the in-range recursion runs");
    assert_eq!(run.value(), b"55");
    let hits = refuse_hits(SCRIPT_CONFORMANCE_RECURSION_DEPTH);
    assert_eq!(
        hits,
        before + 2,
        "the in-range recursion left no readout: {before} -> {hits}"
    );
    worker.stop().unwrap();
}

/// The depth bound covers nested chains (P4.28a4 fix-check review): the
/// per-chain count check alone does not bound the stack, because a callback
/// at a chain's bottom can start another full chain, and the engine's own
/// C-call-depth check (nCcalls against LUAI_MAXCCALLS, 200) allows far more
/// nesting than the script thread's stack holds — the review's probe, eight
/// nested 1,024-count chains under one pcall, overflowed the stack and
/// aborted the process, where four completed. The run-wide live-frame
/// counter refuses the level that would push the run past one full in-limit
/// chain (1,025 frames), on `script.conformance-recursion-depth`, through
/// the same code-5 branch and readout the per-chain refusal uses. The
/// follow-up run proves the script thread and a fresh VM survive the caught
/// trip; the mutation proof: dropping the counter's check lets the probe
/// abort the test process, and restoring it turns this test green. The
/// readout is part of the proof, not only the message (P4.28a4 fix-check
/// self-review): the id's refusal counter moves by exactly one across this
/// test's own nesting trip, read under the series guard.
#[test]
fn nested_recursive_chains_are_refused_before_the_stack_faults() {
    let _series = refusal_series()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let before = refuse_hits(SCRIPT_CONFORMANCE_RECURSION_DEPTH);
    let mut worker = ScriptThread::start().unwrap();
    let error = worker
        .run_conformance(
            b"local depth = 0\n\
              local function cb(i)\n\
              if i == 1 and depth < 8 then depth += 1; yieldable_recursive(cb, 1024) end\n\
              return 0\n\
              end\n\
              local ok, e = pcall(yieldable_recursive, cb, 1024)\n\
              return tostring(ok) .. ' ' .. tostring(e) .. ' ' .. depth\n",
            "nested.lua",
            ConformanceCase::Lyieldable,
        )
        .expect_err("the nested chains are past the live-frame budget");
    let text = error.to_string();
    assert!(
        text.contains("depth bound"),
        "the refusal names the bound: {text}"
    );
    let hits = refuse_hits(SCRIPT_CONFORMANCE_RECURSION_DEPTH);
    assert_eq!(
        hits,
        before + 1,
        "the nesting trip left exactly one readout on \
         {SCRIPT_CONFORMANCE_RECURSION_DEPTH}: {before} -> {hits}"
    );
    // The caught trip still leaves the thread running: a fresh run completes.
    let run = worker
        .run_conformance(b"return \"OK\"\n", "after.lua", ConformanceCase::Lyieldable)
        .expect("the thread runs after the nested refusal");
    assert_eq!(run.value(), b"OK");
    worker.stop().unwrap();
}

/// Sequential in-limit chains all complete (P4.28a4 fix-check self-review):
/// the run-wide counter releases a chain's frames when the chain completes,
/// so the second in-limit chain is not refused for the first's accumulated
/// levels — the self-review's own case: two sequential full 1,024-count
/// chains, the first's 524,800 sum dropped and the second returning the
/// pinned 55. Before the release, the first chain's 1,025 levels were still
/// counted when the second started, and this run was refused on
/// `script.conformance-recursion-depth` with no nesting anywhere.
#[test]
fn sequential_in_limit_chains_all_complete() {
    let mut worker = ScriptThread::start().unwrap();
    let run = worker
        .run_conformance(
            b"yieldable_recursive(function(i) return i end, 1024)\n\
              return tostring(yieldable_recursive(function(i) return i end, 10))\n",
            "seq.lua",
            ConformanceCase::Lyieldable,
        )
        .expect("the second in-limit chain is not refused for the first's levels");
    assert_eq!(run.value(), b"55");
    worker.stop().unwrap();
}

/// Nesting inside the budget still completes: the counter bounds the run's
/// live frames, it does not forbid nesting. The review's probe shape with
/// small chains — a callback nests a 4-count chain at the bottom of each
/// chain, twice — stays far inside the budget. The sums are the pinned
/// helper's own: each chain returns 4+3+2+1, the nested results discarded by
/// the callback, and the depth counter stops at 2.
#[test]
fn recursion_nested_inside_the_budget_completes() {
    let mut worker = ScriptThread::start().unwrap();
    let run = worker
        .run_conformance(
            b"local depth = 0\n\
              local function cb(i)\n\
              if i == 1 and depth < 2 then depth += 1; yieldable_recursive(cb, 4) end\n\
              return i\n\
              end\n\
              return tostring(yieldable_recursive(cb, 4)) .. ' ' .. depth\n",
            "nested.lua",
            ConformanceCase::Lyieldable,
        )
        .expect("the nested chains inside the budget complete");
    assert_eq!(run.value(), b"10 2");
    worker.stop().unwrap();
}

/// The resume loop resumes after every break, as the pinned loop does
/// (`tests/SLConformance.test.cpp` 331-338): the third re-review's scenario —
/// voluntary `breaker()` calls past the eight-resume cap this entry used to
/// carry — completes instead of failing with "conformance script did not
/// finish". Seven breaks passed under the cap and eight failed it; twelve
/// breaks here stay far inside the wall-time bound, which is the only stop
/// for a script that keeps breaking.
#[test]
fn voluntary_breaks_beyond_the_old_cap_still_complete() {
    let mut worker = ScriptThread::start().unwrap();
    let mut source = String::new();
    for _ in 0..12 {
        source.push_str("breaker()\n");
    }
    source.push_str("return \"OK\"\n");
    let run = worker
        .run_conformance(source.as_bytes(), "breaks.lua", ConformanceCase::LLEvents)
        .expect("twelve voluntary breaks must complete");
    assert_eq!(run.value(), b"OK");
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
            .run_conformance(source.as_bytes(), "probe.lua", ConformanceCase::Value)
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
            .run_conformance(source.as_bytes(), "probe.lua", ConformanceCase::Value)
            .unwrap_or_else(|error| panic!("the value check {expr} did not run: {error}"));
        assert_eq!(run.value(), want.as_bytes(), "the value check {expr}");
    }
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
        .run_conformance(source, "verdict-probe.lua", ConformanceCase::Value)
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
            "verdict-probe.lua",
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
            "verdict-probe.lua",
            ConformanceCase::Value,
        )
        .expect("the reversed chunk runs");
    assert!(!reversed.passes(), "the reversed chunk must not pass");
    // A NUL at the front reads as nothing at all.
    let leading = worker
        .run_conformance(
            b"return string.char(0) .. \"OK\"\n",
            "verdict-probe.lua",
            ConformanceCase::Value,
        )
        .expect("the leading-NUL chunk runs");
    assert_eq!(leading.value(), b"\0OK", "the record keeps the leading NUL");
    assert!(!leading.passes(), "a leading NUL reads as nothing");
    assert!(
        leading.matches(b""),
        "a leading NUL reads as the empty string"
    );
    // A value with no NUL compares whole, as the four pinned cases do.
    let plain = worker
        .run_conformance(
            b"return \"OK\"\n",
            "verdict-probe.lua",
            ConformanceCase::Value,
        )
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
            .run_conformance(
                b"return string.rep(\"x\", 4096)\n",
                "verdict-probe.lua",
                ConformanceCase::Value,
            )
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
            .run_conformance(source, "verdict-probe.lua", ConformanceCase::Value)
            .unwrap_or_else(|error| {
                panic!("{} did not run: {error}", String::from_utf8_lossy(source))
            });
        assert_eq!(run.value(), b"", "{}", String::from_utf8_lossy(source));
        assert!(!run.passes(), "{}", String::from_utf8_lossy(source));
    }
    let number = worker
        .run_conformance(
            b"return \"OK\", 42\n",
            "verdict-probe.lua",
            ConformanceCase::Value,
        )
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
            .run_conformance(source, "verdict-probe.lua", ConformanceCase::Value)
            .unwrap_or_else(|error| panic!("{label} did not run: {error}"));
        assert_eq!(run.value(), bytes.unwrap_or(b""), "record of {label}");
        assert_eq!(run.passes(), *pass, "verdict of {label}");
    }
    worker.stop().unwrap();
}

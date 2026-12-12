// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The second configuration of the pinned suite's
//! dangerouslyexecuterequiredmodule case (P4.28a3).
//!
//! The bare VM runs `dangerouslyexecuterequiredmodule.lua` under both values
//! of `FFlag::LuauCoroutineFinally` (`tests/SLConformance.test.cpp`
//! 1038-1045): the flag selects the finish path the yield rejection takes
//! (`VM/src/lcorolib.cpp` 666-669, `auxsandboxedfinishy` versus
//! `auxsandboxedfinish`) and the coroutine table's shape at VM open (789-814,
//! the `finally` global only under the flag). `conformance_scripts.rs` runs
//! the engine's default configuration; this file runs the flag's true value,
//! so a regression in either finish path fails a committed check.
//!
//! The flag is a process-wide VM global (`VM/src/lapi.cpp` 27, default
//! false) that the engine never sets itself — only the pinned test tree's
//! `ScopedFastFlag` does. This file is its own integration test, so cargo
//! runs it as its own process: the process sets the flag before the script
//! thread starts, the way the review's isolated run did, and runs this one
//! configuration alone. The probe below proves the flag took effect through
//! the engine's own open-time read — the coroutine library the VM opened
//! carries `finally` only under the flag — so the case cannot pass on a
//! silently defaulted flag. The with-breaks companion of 1035 stays on
//! P4.28b, as the row says.

#![cfg(feature = "conformance")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use ferroan_scripting::{ConformanceCase, ScriptThread, set_conformance_coroutine_finally};

/// dangerouslyexecuterequiredmodule under LuauCoroutineFinally
/// (tests/SLConformance.test.cpp 1038-1045, the `finally` subcase).
#[test]
fn dangerouslyexecuterequiredmodule_passes_under_coroutine_finally() {
    // Before the script thread starts, so every VM this process opens — the
    // probe's and the case's — reads the flag at luaopen_coroutine.
    set_conformance_coroutine_finally(true);

    // The engine's own open-time read: under the flag the coroutine table is
    // the one that carries `finally` (lcorolib.cpp 789-806), and without it
    // the table is the deprecated one. A setter that did not reach the flag
    // the VM reads leaves this "nil", and the case below unproven.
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
        b"function",
        "the VM did not open the coroutine library under LuauCoroutineFinally"
    );

    // The pinned script, unedited, from the tree the build stages under
    // OUT_DIR; the digest test in conformance_scripts.rs pins its bytes.
    let path = PathBuf::from(env!("OUT_DIR"))
        .join("slua-src")
        .join("tests")
        .join("conformance")
        .join("dangerouslyexecuterequiredmodule.lua");
    let script = std::fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let run = worker
        .run_conformance(
            &script,
            "dangerouslyexecuterequiredmodule.lua",
            ConformanceCase::Value,
        )
        .unwrap_or_else(|error| {
            panic!(
                "dangerouslyexecuterequiredmodule.lua did not pass under \
                 LuauCoroutineFinally: {error}"
            )
        });
    assert!(
        run.passes(),
        "the script did not return OK, recorded {:?}",
        run.value()
    );
    worker.stop().unwrap();
}

// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Bounded observations of the Q402 findings whose tests only computed
//! counts.
//!
//! F062, F067, F068 and F087 asked the private ring builders and the sculpt
//! sampler for work no production caller can ask for: a node vector that
//! grows past memory, an angle vector that grows past memory, and a copy
//! whose reserve ran the fuzzer's machine past 20 s. Each of those findings
//! now carries one bounded observation of the original operation: the test
//! re-executes this binary as a child under a small address-space cap
//! (`prlimit --as`) and the child runs the original call with the finding's
//! stored input. What the child did inside the cap is the observation; the
//! totals the decoded counts imply stay separate and are recorded in
//! `docs/found/Q402.md`.
//!
//! Linux only: the cap comes from `prlimit`. The F087 observation runs in a
//! release build only, because the debug build's destination guard fires
//! before the reserve and the copy the finding describes.

use std::os::unix::process::ExitStatusExt;
use std::process::Command;
use std::time::{Duration, Instant};

/// Set on the re-executed child so the test runs the operation itself.
const CHILD_MARKER: &str = "FERROAN_BUDGET_OBSERVATION_CHILD";

/// The code the child exits with when the operation completed inside the
/// budget instead of being stopped by it.
const COMPLETED_INSIDE_BUDGET: i32 = 97;

/// SIGABRT: the signal the allocator's failure handler raises on a refused
/// allocation, when the child dies on it.
const SIGABRT: i32 = 6;

/// What the budgeted child did.
#[derive(Debug)]
pub(crate) struct Observation {
    /// The child's exit code, when it exited on its own.
    pub code: Option<i32>,
    /// The signal that killed the child, when a signal did.
    pub signal: Option<i32>,
    /// The child's stderr: the allocator prints a refused request there.
    pub stderr: String,
    /// Wall time from spawn to reap.
    pub elapsed: Duration,
}

impl Observation {
    /// The size in the allocator's `memory allocation of N bytes failed`
    /// line, when the child died on a refused allocation.
    pub fn refused_allocation(&self) -> Option<u64> {
        let (_, rest) = self.stderr.split_once("memory allocation of ")?;
        let digits: String = rest
            .chars()
            .take_while(|character| character.is_ascii_digit())
            .collect();
        digits.parse().ok()
    }

    /// True when the child died on SIGABRT: the allocator's failure
    /// handler raises it on a refused allocation.
    pub fn aborted(&self) -> bool {
        self.signal == Some(SIGABRT)
    }

    /// True when the operation completed inside the budget instead of being
    /// stopped by it.
    pub fn completed_inside_budget(&self) -> bool {
        self.code == Some(COMPLETED_INSIDE_BUDGET)
    }
}

/// Runs `operation` in a re-executed child of this test binary capped at
/// `cap` bytes of address space (`prlimit --as`), and reports what the
/// child did.
///
/// The child runs the test named `test` with [`CHILD_MARKER`] set; that
/// test calls `operation` directly under the cap. An unchecked growth dies
/// on the refused request (SIGABRT, with the size on stderr); a checked
/// reserve like `try_reserve` refuses and the operation returns. The child
/// exits with [`COMPLETED_INSIDE_BUDGET`] once the operation returns inside
/// the cap.
pub(crate) fn observe(cap: u64, test: &str, operation: impl FnOnce()) -> Observation {
    if std::env::var_os(CHILD_MARKER).is_some() {
        operation();
        // The cap is imposed on this process from outside; reaching here
        // means the operation returned inside it.
        std::process::exit(COMPLETED_INSIDE_BUDGET);
    }
    let exe = std::env::current_exe().expect("the test binary path");
    let mut command = Command::new("prlimit");
    command
        .arg(format!("--as={cap}"))
        // `prlimit` execs the command, so the child's status and signals
        // reach this process directly.
        .arg("--")
        .arg(exe)
        .arg("--exact")
        .arg(test)
        .arg("--nocapture")
        .arg("--test-threads=1")
        .env(CHILD_MARKER, "1");
    let start = Instant::now();
    let output = command.output().expect("run the budgeted child");
    Observation {
        code: output.status.code(),
        signal: output.status.signal(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        elapsed: start.elapsed(),
    }
}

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
//! Linux only: the cap comes from `prlimit`, a util-linux userspace tool
//! and not part of the kernel. A host without it cannot impose the cap;
//! [`observe`] reports the skip instead of failing the test on an
//! environmental reason.
//!
//! The cap is the child's first guard, not its only one: the findings show
//! operations with no internal bound, and a cap the allocator does not bite
//! (a different growth pattern, or a cap that is not enforced) would leave
//! the parent waiting forever. The parent therefore allows the child
//! [`CHILD_WALL_BUDGET`] of wall time, kills it past that, records the
//! timeout in the [`Observation`] and reports the hit as
//! `physics.observation-wall`, so the test reports instead of hanging the
//! run. The F087 observation runs in a release build only, because the
//! debug build's destination guard fires before the reserve and the copy
//! the finding describes; in a debug build the test is ignored, which
//! `cargo test` reports, rather than passing on a printed message.

use std::io::{ErrorKind, Read};
use std::os::unix::process::ExitStatusExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use ferroan_diag::{Kind, PHYSICS_OBSERVATION_WALL, refuse};

/// Set on the re-executed child so the test runs the operation itself.
const CHILD_MARKER: &str = "FERROAN_BUDGET_OBSERVATION_CHILD";

/// The code the child exits with when the operation completed inside the
/// budget instead of being stopped by it.
const COMPLETED_INSIDE_BUDGET: i32 = 97;

/// SIGABRT: the signal the allocator's failure handler raises on a refused
/// allocation, when the child dies on it.
const SIGABRT: i32 = 6;

/// How often the parent re-checks the child while it waits. The child's
/// work runs for seconds, so the poll adds no measurable delay and never
/// overshoots the budget by more than one interval.
const POLL: Duration = Duration::from_millis(50);

/// The wall-clock budget for the budgeted child: the seconds the parent
/// allows it before killing it. The address-space cap is the first guard on
/// the child; this is the second, and it reports through
/// `physics.observation-wall` (`docs/LIMITS.md`) when it bites.
const CHILD_WALL_BUDGET: Duration = Duration::from_secs(120);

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
    /// True when the child ran past [`CHILD_WALL_BUDGET`] and was killed.
    /// The observation then says nothing about the operation itself, and
    /// the test that holds it fails on this instead of waiting forever.
    pub timed_out: bool,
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
///
/// The parent waits at most [`CHILD_WALL_BUDGET`]: a child that runs past
/// it — a cap the allocator does not bite, a cap that is not enforced — is
/// killed, the hit is reported as `physics.observation-wall`, and the
/// observation records [`Observation::timed_out`].
///
/// Returns `None` when `prlimit` is not on this host: it is a util-linux
/// userspace tool, not part of the kernel, and without it the cap cannot be
/// imposed. [`observe`] prints why, and the caller reports the skip and
/// returns instead of failing the test on an environmental reason.
pub(crate) fn observe(cap: u64, test: &str, operation: impl FnOnce()) -> Option<Observation> {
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
        // The child's harness output is not part of the observation; its
        // stderr is (the allocator's refused request, any panic).
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .env(CHILD_MARKER, "1");
    let start = Instant::now();
    let mut child = match command.spawn() {
        Ok(child) => child,
        // `prlimit` is not a kernel facility: a host without the tool has
        // no way to impose the cap, and the observation skips.
        Err(error) if error.kind() == ErrorKind::NotFound => {
            eprintln!(
                "the bounded observation for {test} is skipped: prlimit (util-linux) is not on \
                 this host, so the {cap}-byte address-space cap cannot be imposed"
            );
            return None;
        }
        Err(error) => panic!("run the budgeted child: {error}"),
    };
    // The pinned toolchain has no `Child::kill_on_drop`, `start_kill` or
    // `wait_timeout`: the wait polls on this test's own thread — no
    // detached worker — and the budget path signals and reaps in one
    // place, before any later panic can run. A `wait` or `try_wait` error
    // is the only other way out of the loop, and it reports a child this
    // process can no longer wait for, so no panic here strands a running
    // child.
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if start.elapsed() < CHILD_WALL_BUDGET => std::thread::sleep(POLL),
            Ok(None) => {
                // The budget ran out. The cap did not stop the child, or
                // something else holds it: signal it and reap what is
                // left.
                timed_out = true;
                let _ = child.kill();
                break match child.wait() {
                    Ok(status) => status,
                    Err(error) => panic!("reap the killed budgeted child: {error}"),
                };
            }
            Err(error) => panic!("wait for the budgeted child: {error}"),
        }
    };
    let elapsed = start.elapsed();
    if timed_out {
        refuse(
            PHYSICS_OBSERVATION_WALL,
            Kind::Hard,
            CHILD_WALL_BUDGET.as_secs(),
            elapsed.as_secs(),
            "physics.bounded-observation",
        );
    }
    let mut stderr = Vec::new();
    if let Some(mut pipe) = child.stderr.take() {
        // A child that filled the pipe before the budget was killed leaves
        // a partial line; the read error cannot lose more than that.
        let _ = pipe.read_to_end(&mut stderr);
    }
    Some(Observation {
        code: status.code(),
        signal: status.signal(),
        stderr: String::from_utf8_lossy(&stderr).into_owned(),
        elapsed,
        timed_out,
    })
}

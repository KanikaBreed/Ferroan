// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! The YEngine-only report goes through `log_boundary` (Q294, D125).
//!
//! The diagnostic ring is process-wide and keeps a route's first line per
//! minute (`ferroan_diag`'s `take_log`), and the routing port's unit tests
//! report under the same route in parallel, so a ring assertion inside them
//! cannot prove the call under test reported: a sibling's line satisfies it.
//! This is its own test binary with this as the only report, so the ring's
//! one `script.yengine-only` line is this call's, and the unique ids name it.

use ferroan_scripting::{YENGINE_ONLY_ROUTE, refuse_yengine_only};

#[test]
fn the_report_goes_through_log_boundary() {
    // Unique ids no other test in this binary can emit.
    let before = ferroan_diag::render();
    assert!(!before.contains("object=31337 item=424242"));
    let refusal = refuse_yengine_only(31337, 424242, "yoption arrays");
    let after = ferroan_diag::render();
    assert_eq!(refusal.route, YENGINE_ONLY_ROUTE);
    assert!(refusal.message.contains("object=31337 item=424242"));
    // The call reported: the ring gained its line, exactly once, under the
    // route. Without the `log_boundary` call in `refuse_yengine_only` the
    // count stays 0 and this test fails.
    assert_eq!(after.matches("object=31337 item=424242").count(), 1);
    let line = after
        .lines()
        .find(|line| line.contains("object=31337 item=424242"))
        .expect("the report is in the diagnostic ring");
    assert!(line.contains(YENGINE_ONLY_ROUTE), "{line}");
}

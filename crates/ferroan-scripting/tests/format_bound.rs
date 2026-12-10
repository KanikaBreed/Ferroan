// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The Q348 bound on `iwFormatString`'s replacement pass, measured.
//!
//! [`iw_format_string_with`] answers the same outcome with and without
//! [`replace_passes_the_bound`] guarding it: the pin's over-limit path
//! discards the string it found too long (`LSLSystemAPI.cs` 15751-15754), so
//! skipping the allocation that builds it changes nothing a script can see.
//! The one thing the guard changes is the peak the call reaches, and that is
//! what this test reads — `Replace` substitutes every occurrence of `{i}` in
//! one pass, so a format of `{i}` repeats is 341 times longer after a single
//! pass than before it, and a bound applied after the pass bounds the result
//! the pin returns while nothing bounds what the pass allocated to build it.
//!
//! The measurement is the process high-water mark, `VmHWM` from
//! `/proc/self/status`, which only ever grows and so reads the peak of the
//! largest call the process has made. Two things keep it honest. The test is
//! alone in its binary, so no parallel test's allocation enters the mark
//! between the two reads, and it asserts the mark *before* the call is below
//! the ceiling too, so a binary that had already peaked above it fails rather
//! than passing on a delta of zero. The ceiling is set well above what the
//! guarded walk reaches and well below what the unguarded one does
//! (docs/found/Q348.md carries both figures and the `prlimit` ladder).
//!
//! Linux only: the mark comes from `/proc`. The whole file is gated, so the
//! other two hosts build an empty test binary rather than a dead one.

#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::Read;

use ferroan_scripting::{LslValue, iw_format_string_with};

/// Bytes read from one `/proc/self/status`. The kernel writes about 1.5 KiB;
/// the read is bounded because a `/proc` file declares no length.
const STATUS_BYTES: u64 = 16 * 1024;

/// The peak this test allows itself, in KiB. Measured on the charge-legal
/// input below: 7428 KiB guarded, 356288 KiB with the guard unable to fire,
/// a 48x ratio, so 32 MiB sits 4.4x above what the walk costs and 10.9x below
/// what one unguarded pass costs. The mutation read 356256 KiB on its first
/// run and 356288 on its second, the allocator's noise between them; the
/// figures docs/found/Q348.md and the commit carry are the second's. The
/// `prlimit` ladder is there too.
const PEAK_CEILING_KIB: u64 = 32_768;

/// The process's high-water mark in KiB, or `u64::MAX` when the kernel gave
/// the test nothing to read — a missing line then fails the ceiling rather
/// than passing it.
fn peak_kib() -> u64 {
    let Ok(file) = std::fs::File::open("/proc/self/status") else {
        return u64::MAX;
    };
    let mut text = String::new();
    if file.take(STATUS_BYTES).read_to_string(&mut text).is_err() {
        return u64::MAX;
    }
    for line in text.lines() {
        let Some(rest) = line.strip_prefix("VmHWM:") else {
            continue;
        };
        let Some(kib) = rest.trim().strip_suffix("kB") else {
            continue;
        };
        if let Ok(value) = kib.trim().parse::<u64>() {
            return value;
        }
    }
    u64::MAX
}

#[test]
fn one_replacement_pass_allocates_nothing_past_the_bound() {
    let before = peak_kib();
    assert!(
        before < PEAK_CEILING_KIB,
        "the process was already at {before} KiB before the call, so the \
         ceiling below would prove nothing"
    );

    // The charge-legal worst case: 349000 occurrences of `{0}` are 1047000
    // bytes and one member's text is 1023 more, so the boundary charges that
    // member's 48-byte block with them — 1048071 against
    // `script.format-bytes`' 1048576 (`FORMAT_BUDGET`, `format_entries_charge`
    // at executor.rs 4195-4211) — with 505 bytes to spare. One unguarded pass
    // over the format leaves 357027000 units.
    let format = "{0}".repeat(349_000);
    let value = LslValue::Str("a".repeat(1023));
    let outcome = iw_format_string_with(&format, &[value], &|| 0u64, true, false);
    assert!(outcome.over_limit, "the call answered a result instead");

    let after = peak_kib();
    // The reading itself, so a run under `--nocapture` records what the call
    // cost rather than only that it stayed under the ceiling.
    eprintln!("peak {before} KiB before the call, {after} KiB after it");
    assert!(
        after < PEAK_CEILING_KIB,
        "the pass peaked at {after} KiB against a {PEAK_CEILING_KIB} KiB \
         ceiling: the bound is applied after the replacement, not before it"
    );
}

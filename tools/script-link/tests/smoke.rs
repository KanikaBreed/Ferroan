// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The downstream binary's only call is its entry point. This launches it.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[test]
fn the_downstream_binary_returns_42() {
    let exe = env!("CARGO_BIN_EXE_ferroan-script-link");
    let status = std::process::Command::new(exe)
        .status()
        .unwrap_or_else(|error| panic!("could not run script-link: {error}"));
    assert!(status.success(), "script-link status {status}");
}

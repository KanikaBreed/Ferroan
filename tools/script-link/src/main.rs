// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Links `ferroan-scripting` from a separate binary.
//!
//! The crate's own tests link the engine because Cargo passes the archives
//! to that final target. A downstream binary inherits `cargo:rustc-link-lib`
//! instead. This program is that binary: it runs one integral chunk on the
//! script thread.

fn main() {
    let worker = match ferroan_scripting::ScriptThread::start() {
        Ok(worker) => worker,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    match worker.eval(b"return 40 + 2") {
        Ok(42) => {}
        Ok(other) => {
            eprintln!("script returned {other}");
            std::process::exit(1);
        }
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    }
}

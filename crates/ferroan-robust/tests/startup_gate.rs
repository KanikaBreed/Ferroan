// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Q36a: the startup gate the process claims. An ini that selects
//! `[LoginService]` makes the process refuse startup with the module the
//! section names (`run()`'s `if login`), and an ini with no service section
//! at all answers the no-sections error, which names LoginService beside
//! the others - the `&& !login` clause that keeps a login-only ini from
//! answering that instead. Nothing else in the repository drives that
//! wiring: the `login_wire` tests stop at `LoginSetup`, and the shipped-ini
//! refusal `docs/found/Q36a.md` records is this gate. The spawns run the
//! gate before any bind or database open, so they need no ports, accounts
//! or fixtures - only the ini the working directory names, which the
//! arguments' defaults pick up (`OpenSim.Server.GridServer.ini`, and the
//! absent `config` directory the loader skips).

use std::fs;
use std::io::Read as _;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use ferroan_services::login::PIN_MODULE;

static DIRS: AtomicUsize = AtomicUsize::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        // A name unique to this run - pid, nanoseconds and a per-process
        // counter - so the Drop below only ever removes a directory this run
        // created; a reused pid over a leftover directory from a killed run
        // cannot make this name an existing one. ferroan-testkit's TempDir
        // names its folder the same way.
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|since| since.as_nanos())
            .unwrap_or_default();
        let dir = std::env::temp_dir().join(format!(
            "ferroan-robust-startup-{tag}-{}-{nanos}-{}",
            std::process::id(),
            DIRS.fetch_add(1, Ordering::SeqCst)
        ));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The process's answer to an ini: its exit code and its stderr, the one
/// stream `main` writes the refusal to. A gate that misfires and serves
/// instead of refusing would block here forever, so the wait runs against
/// a deadline and kills the child rather than hanging the test binary.
fn refuse_with(ini: &str) -> (Option<i32>, String) {
    let dir = TempDir::new("gate");
    fs::write(dir.path("OpenSim.Server.GridServer.ini"), ini).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_ferroan-robust"))
        .current_dir(&dir.0)
        .env_remove("LOGDIR")
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("the process outlived the gate: it served instead of refusing");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let mut stderr = String::new();
    if let Some(mut pipe) = child.stderr.take() {
        pipe.read_to_string(&mut stderr).unwrap();
    }
    (status.code(), stderr)
}

/// An ini that selects `[LoginService]`: the process refuses the module the
/// section names, with the text `LoginSetup::refusal` carries.
#[test]
fn the_login_section_refuses_the_startup() {
    let (code, stderr) = refuse_with(&format!(
        "[Network]\nport = 9002\n\n[LoginService]\nLocalServiceModule = {PIN_MODULE}\n"
    ));
    assert_eq!(code, Some(1), "the refusal's exit code; stderr: {stderr}");
    let refusal = format!(
        "the login section names {PIN_MODULE}; this build does not serve a login service yet"
    );
    assert!(
        stderr.contains(&format!("ferroan-robust: {refusal}")),
        "the refusal main wrote: {stderr}"
    );
}

/// An ini with `[Network]` and no service section at all: the no-sections
/// error, which names LoginService beside the other sections.
#[test]
fn the_no_sections_error_names_the_login_service() {
    let (code, stderr) = refuse_with("[Network]\nport = 9002\n");
    assert_eq!(code, Some(1), "the refusal's exit code; stderr: {stderr}");
    assert!(
        stderr.contains("no AssetService,") && stderr.contains("or LoginService section"),
        "the no-sections error main wrote: {stderr}"
    );
}

/// `[LoginService]` without a module: the validation `LoginSetup::open`
/// makes before the refusal, answered by the process rather than served.
#[test]
fn the_login_section_without_a_module_is_refused() {
    let (code, stderr) =
        refuse_with("[Network]\nport = 9002\n\n[LoginService]\nHasProxy = false\n");
    assert_eq!(code, Some(1), "the refusal's exit code; stderr: {stderr}");
    assert!(
        stderr.contains("ferroan-robust: No LocalServiceModule for LoginService in config file"),
        "the validation error main wrote: {stderr}"
    );
}

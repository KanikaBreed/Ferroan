// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Build and run the Jolt oracles against the pinned checkout.
//! Build output goes under `.scratch/`, never into the checkout.
//!
//! `jolt generate` and `jolt verify` run the matched-native `drop` (P3.0).
//! Ordinary `cargo xtask check` does not run them.
//! `jolt file` calls one pinned method and does not start native code.
//! `jolt record` runs the pinned harness in-process and does not start a region.
//!
//! These tasks build the `OpenSim-Tranquillity-jolt` row of
//! `docs/REFERENCES.md`, not the main `OpenSim-Tranquillity` row (D157). The
//! revision is checked out from the shared checkout into
//! `.scratch/oracle-sources/OpenSim-Tranquillity-jolt`, and the projects get
//! that clone as `FerroanTranquillity`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use crate::oracle_reference::{JOLT_CLONE, Pins};

/// The Tranquillity revision the Jolt oracles build (D157).
pub(crate) fn tranquillity_pin(pins: &Pins) -> &str {
    &pins.tranquillity_jolt
}

pub(crate) fn substeps(writing: bool) -> ExitCode {
    run(Job {
        writing,
        fixture_rel: "fixtures/jolt/substeps.json",
        write_action: "substeps-generate",
        check_action: "substeps-verify",
        label: "jolt",
        project_rel: "tools/jolt-oracle/JoltOracle.csproj",
        artifacts_rel: ".scratch/jolt-oracle/artifacts",
        clear_physics_rate: false,
        pass_reference: false,
    })
}

pub(crate) fn config(writing: bool) -> ExitCode {
    run(Job {
        writing,
        fixture_rel: "fixtures/jolt-config",
        write_action: "generate",
        check_action: "verify",
        label: "jolt-config",
        project_rel: "tools/jolt-config-oracle/JoltConfigOracle.csproj",
        artifacts_rel: ".scratch/jolt-config-oracle/artifacts",
        clear_physics_rate: false,
        pass_reference: true,
    })
}

pub(crate) fn file(writing: bool) -> ExitCode {
    run(Job {
        writing,
        fixture_rel: "fixtures/jolt-file",
        write_action: "file-generate",
        check_action: "file-verify",
        label: "jolt-file",
        project_rel: "tools/jolt-config-oracle/JoltConfigOracle.csproj",
        artifacts_rel: ".scratch/jolt-config-oracle/artifacts",
        clear_physics_rate: false,
        pass_reference: true,
    })
}

pub(crate) fn record(writing: bool) -> ExitCode {
    run(Job {
        writing,
        fixture_rel: "fixtures/jolt-record",
        write_action: "generate",
        check_action: "verify",
        label: "jolt-record",
        project_rel: "tools/jolt-config-oracle/JoltRecordOracle.csproj",
        artifacts_rel: ".scratch/jolt-record-oracle/artifacts",
        clear_physics_rate: true,
        pass_reference: true,
    })
}

/// Matched-native `drop` at physics rate 45. Not part of `cargo xtask check`.
pub(crate) fn generate(writing: bool) -> ExitCode {
    run(Job {
        writing,
        fixture_rel: "fixtures/jolt-matched",
        write_action: "generate",
        check_action: "verify",
        label: "jolt-matched",
        project_rel: "tools/jolt-oracle/JoltMatchedOracle.csproj",
        artifacts_rel: ".scratch/jolt-matched-oracle/artifacts",
        clear_physics_rate: true,
        pass_reference: true,
    })
}

struct Job {
    writing: bool,
    fixture_rel: &'static str,
    write_action: &'static str,
    check_action: &'static str,
    label: &'static str,
    project_rel: &'static str,
    artifacts_rel: &'static str,
    clear_physics_rate: bool,
    /// Pass `--reference <clone>` to the program (all but `substeps`).
    pass_reference: bool,
}

/// `git rev-parse HEAD` of the Jolt clone, which must be the Jolt pin, clean,
/// and hold the Jolt module.
fn pinned_and_checked(checkout: &Path) -> Result<String, String> {
    let pins = crate::oracle_reference::read_pins()?;
    let pin = tranquillity_pin(&pins);
    let module = checkout.join("Source/OpenSim.Region.PhysicsModules.Jolt");
    if !module.is_dir() {
        return Err(format!("missing {}", module.display()));
    }
    let actual = crate::oracle_reference::require_head(checkout, JOLT_CLONE, pin)?;
    let status = git(checkout, &["status", "--porcelain"])?;
    if !status.is_empty() {
        return Err(format!(
            "{}: {JOLT_CLONE} clone is not clean; the oracle only reads it:\n{status}",
            checkout.display()
        ));
    }
    Ok(actual)
}

fn git(directory: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(directory)
        .args(args)
        .output()
        .map_err(|error| format!("could not run git: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "git {} failed: {}",
            args.first().copied().unwrap_or("git"),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn run(job: Job) -> ExitCode {
    let root = crate::repo_root();
    let checkout = match crate::http_oracle::reference_root()
        .and_then(crate::oracle_reference::prepare_jolt)
    {
        Ok(path) => path,
        Err(error) => {
            eprintln!("{}: {error}", job.label);
            return ExitCode::FAILURE;
        }
    };
    let reference: PathBuf = match checkout.parent() {
        Some(parent) => parent.to_path_buf(),
        None => {
            eprintln!("{}: {} has no parent", job.label, checkout.display());
            return ExitCode::FAILURE;
        }
    };
    let revision = match pinned_and_checked(&checkout) {
        Ok(revision) => revision,
        Err(error) => {
            eprintln!("{}: {error}", job.label);
            return ExitCode::FAILURE;
        }
    };
    let artifacts = root.join(job.artifacts_rel);
    let tmp = root.join(".scratch/tmp");
    if let Err(error) = fs::create_dir_all(&artifacts).and_then(|_| fs::create_dir_all(&tmp)) {
        eprintln!(
            "{}: could not create {}: {error}",
            job.label,
            artifacts.display()
        );
        return ExitCode::FAILURE;
    }
    let project = root.join(job.project_rel);
    let fixture = root.join(job.fixture_rel);
    let action = if job.writing {
        job.write_action
    } else {
        job.check_action
    };
    let dotnet = Dotnet {
        root: &root,
        reference: &reference,
        checkout: &checkout,
        artifacts: &artifacts,
        project: &project,
        label: job.label,
        clear_physics_rate: job.clear_physics_rate,
    };
    if !dotnet.run("build", false, &[]) {
        return fail_if_dirty(&checkout, job.label);
    }
    if let Err(error) = pinned_and_checked(&checkout) {
        eprintln!("{}: {error}", job.label);
        return ExitCode::FAILURE;
    }
    let mut args = vec![
        action.to_string(),
        fixture.display().to_string(),
        "--revision".to_string(),
        revision.clone(),
    ];
    if job.pass_reference {
        args.push("--reference".to_string());
        args.push(checkout.display().to_string());
    }
    if !dotnet.run("run", true, &args) {
        return fail_if_dirty(&checkout, job.label);
    }
    if let Err(error) = pinned_and_checked(&checkout) {
        eprintln!("{}: {error}", job.label);
        return ExitCode::FAILURE;
    }
    println!("{}: {action} passed against {revision}", job.label);
    ExitCode::SUCCESS
}

fn fail_if_dirty(checkout: &Path, label: &str) -> ExitCode {
    if let Err(error) = pinned_and_checked(checkout) {
        eprintln!("{label}: {error}");
    }
    ExitCode::FAILURE
}

struct Dotnet<'a> {
    root: &'a Path,
    reference: &'a Path,
    checkout: &'a Path,
    artifacts: &'a Path,
    project: &'a Path,
    label: &'a str,
    clear_physics_rate: bool,
}

impl Dotnet<'_> {
    fn run(&self, action: &str, no_build: bool, program_args: &[String]) -> bool {
        let tmp = self.root.join(".scratch/tmp");
        let mut command = crate::dotnet_ci::command("dotnet");
        command
            .current_dir(self.root)
            .env("TMPDIR", &tmp)
            .env("TMP", &tmp)
            .env("TEMP", &tmp);
        if self.clear_physics_rate {
            command.env_remove("JOLT_HARNESS_PHYSICS_RATE");
        }
        command.arg(action);
        if action == "run" {
            command.arg("--project").arg(self.project);
        } else {
            command.arg(self.project);
        }
        command
            .arg("-c")
            .arg("Release")
            .arg("--verbosity")
            .arg("minimal")
            .arg(format!("-p:FerroanRef={}", self.reference.display()))
            .arg(format!(
                "-p:FerroanTranquillity={}",
                self.checkout.display()
            ))
            .arg("-p:UseArtifactsOutput=true")
            .arg(format!("-p:ArtifactsPath={}", self.artifacts.display()))
            .arg("-p:GeneratePackageOnBuild=false")
            .arg("-p:TreatWarningsAsErrors=false")
            .arg("-p:UseSharedCompilation=false")
            .arg("-p:ContinuousIntegrationBuild=true")
            .arg(crate::dotnet_ci::CLOUD_BUILD_VERSION_VARS_OFF);
        if no_build {
            command.arg("--no-build");
        }
        if !program_args.is_empty() {
            command.arg("--");
            command.args(program_args);
        }
        let shown = self
            .project
            .strip_prefix(self.root)
            .unwrap_or(self.project)
            .display();
        if program_args.is_empty() {
            println!("$ dotnet {action} -c Release {shown}");
        } else {
            println!(
                "$ dotnet {action} -c Release {shown} -- {}",
                program_args.join(" ")
            );
        }
        match command.status() {
            Ok(status) if status.success() => true,
            Ok(status) => {
                eprintln!("{}: dotnet exited with {status}", self.label);
                false
            }
            Err(error) => {
                eprintln!(
                    "{}: could not run dotnet (the .NET SDK is required for Jolt fixtures): {error}",
                    self.label
                );
                false
            }
        }
    }
}

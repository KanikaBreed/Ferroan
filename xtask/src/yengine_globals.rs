// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Rebuild `tools/yengine-globals-oracle` against a task-owned clone of the pin
//! and write or diff `fixtures/yengine-globals`. The shared reference checkout
//! is only read. This command is not part of `cargo xtask check`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use crate::asset_oracle::{
    checkout_is_clean, fail_if_dirty, git, pinned_and_checked, reference_root,
};
use crate::oracle_reference::prepare;

const LABEL: &str = "yengine-globals";
const ARTIFACTS: &str = ".scratch/yengine-globals/artifacts";
const EXTENSIONS: &str = ".scratch/yengine-globals/msbuild";
const PROJECT: &str = "tools/yengine-globals-oracle/YEngineGlobalsOracle.csproj";
const LOGGING: &str = "tools/yengine-globals-oracle/Logging.props";
const FIXTURE: &str = "fixtures/yengine-globals";
const FRESH: &str = ".scratch/yengine-globals/fresh";
const DLL_NAME: &str = "YEngineGlobalsOracle.dll";
const PUBLISHED: &[&str] = &["cases.json", "digest.json"];

pub fn generate() -> ExitCode {
    run(true)
}

pub fn verify() -> ExitCode {
    run(false)
}

fn run(write_fixture: bool) -> ExitCode {
    let (dll, reference) = match build_oracle() {
        Ok(built) => built,
        Err(code) => return code,
    };
    let root = crate::repo_root();
    let dest = if write_fixture {
        root.join(FIXTURE)
    } else {
        root.join(FRESH)
    };
    if !write_fixture
        && dest.exists()
        && let Err(error) = fs::remove_dir_all(&dest)
    {
        eprintln!("{LABEL}: could not clear {}: {error}", dest.display());
        return ExitCode::FAILURE;
    }
    if let Err(error) = fs::create_dir_all(&dest) {
        eprintln!("{LABEL}: could not create {}: {error}", dest.display());
        return ExitCode::FAILURE;
    }
    if !run_oracle(&root, &dll, &reference, &dest) {
        return ExitCode::FAILURE;
    }
    if write_fixture {
        println!("{LABEL}: wrote {FIXTURE}");
        return ExitCode::SUCCESS;
    }
    match diff(&root.join(FIXTURE), &dest) {
        Ok(()) => {
            println!("{LABEL}: {FIXTURE} matches the pin");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{LABEL}: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run_oracle(root: &Path, dll: &Path, reference: &Path, dest: &Path) -> bool {
    let mut command = crate::dotnet_ci::command("dotnet");
    command
        .current_dir(root)
        .env("FERROAN_REF", reference)
        .arg(dll)
        .arg(dest);
    println!(
        "$ FERROAN_REF=.scratch/oracle-sources dotnet {} {}",
        display(root, dll),
        display(root, dest)
    );
    let output = match command.output() {
        Ok(output) => output,
        Err(error) => {
            eprintln!("{LABEL}: could not run dotnet: {error}");
            return false;
        }
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !stderr.trim().is_empty() {
        eprint!("{stderr}");
    }
    if !output.status.success() {
        eprintln!(
            "{LABEL}: oracle exited with {}\n{}",
            output.status,
            stdout.trim()
        );
        return false;
    }
    if !stdout.trim().is_empty() {
        println!("{}", stdout.trim());
    }
    true
}

fn build_oracle() -> Result<(PathBuf, PathBuf), ExitCode> {
    let root = crate::repo_root();
    let source = match reference_root() {
        Ok(path) => path.join("OpenSim-Tranquillity"),
        Err(error) => {
            eprintln!("{LABEL}: {error}");
            return Err(ExitCode::FAILURE);
        }
    };
    let source_head = match git(&source, &["rev-parse", "HEAD"]) {
        Ok(head) => head,
        Err(error) => {
            eprintln!("{LABEL}: {error}");
            return Err(ExitCode::FAILURE);
        }
    };
    let Some(parent) = source.parent().map(Path::to_path_buf) else {
        eprintln!("{LABEL}: the reference checkout has no parent");
        return Err(ExitCode::FAILURE);
    };
    let reference = match prepare(parent) {
        Ok(path) => path,
        Err(error) => {
            eprintln!("{LABEL}: {error}");
            return Err(ExitCode::FAILURE);
        }
    };
    let pinned = match fs::read_to_string(root.join("docs/REFERENCES.md"))
        .map_err(|error| error.to_string())
        .and_then(|text| crate::asset_oracle::pinned_revision(&text))
    {
        Ok(pin) => pin,
        Err(error) => {
            eprintln!("{LABEL}: {error}");
            return Err(ExitCode::FAILURE);
        }
    };
    let clone = reference.join("OpenSim-Tranquillity");
    if let Err(error) = detach_at_pin(&clone, &source, &pinned) {
        eprintln!("{LABEL}: {error}");
        return Err(ExitCode::FAILURE);
    }
    if let Err(error) = pinned_and_checked(&root, &reference) {
        eprintln!("{LABEL}: {error}");
        return Err(ExitCode::FAILURE);
    }
    let artifacts = root.join(ARTIFACTS);
    if let Err(error) = fs::create_dir_all(&artifacts) {
        eprintln!("{LABEL}: could not create {}: {error}", artifacts.display());
        return Err(ExitCode::FAILURE);
    }
    let extensions = root.join(EXTENSIONS);
    if let Err(error) = install_logging(&root, &reference, &extensions) {
        eprintln!("{LABEL}: {error}");
        return Err(ExitCode::FAILURE);
    }
    let project = root.join(PROJECT);
    if !dotnet_build(&root, &reference, &artifacts, &extensions, &project) {
        return Err(fail_if_dirty(LABEL, &reference));
    }
    if !checkout_is_clean(LABEL, &reference) {
        return Err(ExitCode::FAILURE);
    }
    if !source_unchanged(&source, &source_head) {
        return Err(ExitCode::FAILURE);
    }
    match locate_dll(&artifacts) {
        Ok(dll) => Ok((dll, reference)),
        Err(error) => {
            eprintln!("{LABEL}: {error}");
            Err(ExitCode::FAILURE)
        }
    }
}

/// YEngine calls `Microsoft.Extensions.Logging` and does not reference it.
/// The props file is imported from a scratch user-extensions directory so the
/// pin is not edited.
fn install_logging(root: &Path, reference: &Path, extensions: &Path) -> Result<(), String> {
    let version = msbuild_tools_version(root, &root.join(PROJECT), reference)?;
    let dest = extensions
        .join(version)
        .join("Imports")
        .join("Microsoft.Common.props")
        .join("ImportBefore");
    fs::create_dir_all(&dest).map_err(|error| error.to_string())?;
    fs::copy(root.join(LOGGING), dest.join("Logging.props"))
        .map_err(|error| format!("could not copy Logging.props: {error}"))?;
    Ok(())
}

fn msbuild_tools_version(root: &Path, project: &Path, reference: &Path) -> Result<String, String> {
    let mut command = crate::dotnet_ci::command("dotnet");
    command
        .current_dir(root)
        .arg("msbuild")
        .arg(project)
        .arg("-getProperty:MSBuildToolsVersion")
        .arg("-nologo")
        .arg(format!("-p:FerroanRef={}", reference.display()));
    let output = command
        .output()
        .map_err(|error| format!("could not run dotnet msbuild: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "could not read MSBuildToolsVersion ({}): {}",
            output.status,
            stderr.trim()
        ));
    }
    let version = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if version.is_empty()
        || version.contains('/')
        || version.contains('\\')
        || version.contains("..")
        || version.chars().any(char::is_control)
    {
        return Err(format!("unexpected MSBuildToolsVersion {version:?}"));
    }
    Ok(version)
}

fn dotnet_build(
    root: &Path,
    reference: &Path,
    artifacts: &Path,
    extensions: &Path,
    project: &Path,
) -> bool {
    let mut artifacts_arg = artifacts.display().to_string();
    if !artifacts_arg.ends_with('/') {
        artifacts_arg.push('/');
    }
    let mut command = crate::dotnet_ci::command("dotnet");
    command
        .current_dir(root)
        .arg("build")
        .arg(project)
        .arg("-c")
        .arg("Release")
        .arg("--verbosity")
        .arg("minimal")
        .arg("-m:1")
        .arg(format!("-p:FerroanRef={}", reference.display()))
        .arg("-p:UseArtifactsOutput=true")
        .arg(format!("-p:ArtifactsPath={artifacts_arg}"))
        .arg("-p:GeneratePackageOnBuild=false")
        .arg("-p:ContinuousIntegrationBuild=true")
        .arg("-p:UseSharedCompilation=false")
        .arg("-p:TreatWarningsAsErrors=false")
        .arg("-p:ImportUserLocationsByWildcardBeforeMicrosoftCommonProps=true")
        .arg(format!(
            "-p:MSBuildUserExtensionsPath={}",
            extensions.display()
        ))
        .arg(crate::dotnet_ci::CLOUD_BUILD_VERSION_VARS_OFF);
    println!("$ dotnet build -c Release -m:1 {}", display(root, project));
    match command.status() {
        Ok(status) if status.success() => true,
        Ok(status) => {
            eprintln!("{LABEL}: dotnet exited with {status}");
            false
        }
        Err(error) => {
            eprintln!(
                "{LABEL}: could not run dotnet (the .NET SDK is required for this oracle): {error}"
            );
            false
        }
    }
}

fn locate_dll(artifacts: &Path) -> Result<PathBuf, String> {
    let mut found = Vec::new();
    find_app_dll(artifacts, &mut found)?;
    match found.len() {
        1 => Ok(found.remove(0)),
        0 => Err(format!("missing {DLL_NAME} under {}", artifacts.display())),
        _ => Err(format!(
            "several {DLL_NAME} files under {}",
            artifacts.display()
        )),
    }
}

fn find_app_dll(dir: &Path, found: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries = fs::read_dir(dir).map_err(|error| error.to_string())?;
    for entry in entries {
        let entry = entry.map_err(|error| error.to_string())?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if entry.path().is_dir() {
            find_app_dll(&entry.path(), found)?;
        } else if name == DLL_NAME
            && entry
                .path()
                .with_file_name("YEngineGlobalsOracle.deps.json")
                .is_file()
        {
            found.push(entry.path());
        }
    }
    Ok(())
}

fn detach_at_pin(clone: &Path, source: &Path, pin: &str) -> Result<(), String> {
    if git(clone, &["cat-file", "-e", &format!("{pin}^{{commit}}")]).is_err() {
        let remote = source.to_str().ok_or("reference path is not UTF-8")?;
        git(clone, &["fetch", remote, pin])?;
    }
    git(clone, &["checkout", "--detach", pin])?;
    Ok(())
}

fn source_unchanged(source: &Path, head: &str) -> bool {
    let now = match git(source, &["rev-parse", "HEAD"]) {
        Ok(now) => now,
        Err(error) => {
            eprintln!("{LABEL}: {error}");
            return false;
        }
    };
    if now != head {
        eprintln!("{LABEL}: the reference checkout moved from {head} to {now}");
        return false;
    }
    match git(source, &["status", "--porcelain"]) {
        Ok(status) if status.is_empty() => true,
        Ok(status) => {
            eprintln!("{LABEL}: the reference checkout is no longer clean:\n{status}");
            false
        }
        Err(error) => {
            eprintln!("{LABEL}: {error}");
            false
        }
    }
}

fn diff(committed: &Path, fresh: &Path) -> Result<(), String> {
    let mut problems = Vec::new();
    for name in PUBLISHED {
        compare_file(committed, fresh, name, &mut problems);
    }
    compare_dir(committed, fresh, &mut problems);
    match fs::read_dir(fresh) {
        Ok(entries) => {
            for entry in entries {
                let Ok(entry) = entry else {
                    problems.push("could not read a fresh oracle file".to_string());
                    continue;
                };
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if PUBLISHED.contains(&name.as_ref()) || name == "objects" {
                    continue;
                }
                problems.push(format!("oracle wrote an unexpected {name}"));
            }
        }
        Err(error) => problems.push(format!("could not read the fresh directory: {error}")),
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("\n"))
    }
}

/// Compares the two `objects` directories. `committed` and `fresh` are the
/// fixture roots, because `compare_file` joins the `objects/` prefix itself.
fn compare_dir(committed: &Path, fresh: &Path, problems: &mut Vec<String>) {
    let left = match fs::read_dir(committed.join("objects")) {
        Ok(entries) => entries,
        Err(error) => {
            problems.push(format!("could not read committed objects: {error}"));
            return;
        }
    };
    let mut names = Vec::new();
    for entry in left {
        let Ok(entry) = entry else {
            problems.push("could not read a committed object".to_string());
            continue;
        };
        let name = entry.file_name();
        let name = name.to_string_lossy().into_owned();
        if !name.ends_with(".yobj") || !entry.path().is_file() {
            problems.push(format!("committed objects has unexpected {name}"));
            continue;
        }
        names.push(name);
    }
    let right = match fs::read_dir(fresh.join("objects")) {
        Ok(entries) => entries,
        Err(error) => {
            problems.push(format!("oracle did not write objects: {error}"));
            return;
        }
    };
    let mut fresh_names = Vec::new();
    for entry in right {
        let Ok(entry) = entry else {
            problems.push("could not read a fresh object".to_string());
            continue;
        };
        let name = entry.file_name();
        let name = name.to_string_lossy().into_owned();
        if !name.ends_with(".yobj") || !entry.path().is_file() {
            problems.push(format!("oracle wrote unexpected objects/{name}"));
            continue;
        }
        fresh_names.push(name);
    }
    names.sort();
    fresh_names.sort();
    for name in &names {
        match fresh_names.iter().position(|item| item == name) {
            Some(position) => {
                fresh_names.remove(position);
                compare_file(committed, fresh, &format!("objects/{name}"), problems);
            }
            None => problems.push(format!("oracle did not write objects/{name}")),
        }
    }
    for name in fresh_names {
        problems.push(format!("oracle wrote an extra objects/{name}"));
    }
}

fn compare_file(committed: &Path, fresh: &Path, name: &str, problems: &mut Vec<String>) {
    let left = match fs::read(committed.join(name)) {
        Ok(bytes) => bytes,
        Err(error) => {
            problems.push(format!("could not read {FIXTURE}/{name}: {error}"));
            return;
        }
    };
    let right = match fs::read(fresh.join(name)) {
        Ok(bytes) => bytes,
        Err(error) => {
            problems.push(format!("oracle did not write {name}: {error}"));
            return;
        }
    };
    if left != right {
        problems.push(format!(
            "{FIXTURE}/{name} differs from the pin (committed {}, fresh {})",
            left.len(),
            right.len()
        ));
    }
}

fn display(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .display()
        .to_string()
}

// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Run the admission, object-permissions, OAR-owner and OAR-parcel oracles against the pinned modules.
//! The script oracle (P4.19) runs the same way.

use std::fs;
use std::path::Path;
use std::process::{Command, ExitCode};

pub fn run(name: &str, project: &str, writing: bool) -> ExitCode {
    run_into(name, project, name, writing)
}

/// [`run`] with the fixture directory named apart from the tool:
/// `tools/<name>-oracle/<project>.csproj` writes or checks `fixtures/<fixtures>`.
pub fn run_into(name: &str, project: &str, fixtures: &str, writing: bool) -> ExitCode {
    match run_inner(name, project, fixtures, writing) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("oracle: {error}");
            ExitCode::FAILURE
        }
    }
}

/// [`run_into`] with the tool's `--doc <doc>` argument appended to the action.
/// The experience tool writes two documents from one build — Q643's
/// `caps.json` and Q644's `preferences.json` — and both take the same fixture
/// directory and the same revision.
pub fn run_into_doc(
    name: &str,
    project: &str,
    fixtures: &str,
    doc: &str,
    writing: bool,
) -> ExitCode {
    match run_inner_doc(name, project, fixtures, Some(doc), writing) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("oracle: {error}");
            ExitCode::FAILURE
        }
    }
}

/// `oar-save verify` plus the D180 load proof. Once the pinned writer has
/// reproduced `fixtures/oar-save`, the gated scene test writes the tall
/// (4095 m cell) archive through `save_oar` and the oracle reads its
/// `terrains/` member back with the pin's `RAW32.LoadStream` — the evidence
/// D180 names, and the member the pin's own gate would have left empty.
pub fn run_oar_save_verify() -> ExitCode {
    let status = run("oar-save", "OarSaveOracle", false);
    if status != ExitCode::SUCCESS {
        return status;
    }
    let root = crate::repo_root();
    let dll =
        root.join(".scratch/oar-save-oracle/artifacts/bin/OarSaveOracle/release/OarSaveOracle.dll");
    if !dll.is_file() {
        eprintln!("oracle: {} is missing", dll.display());
        return ExitCode::FAILURE;
    }
    let mut command = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    command
        .current_dir(root)
        .env("FERROAN_OAR_SAVE_LOAD", "1")
        .env("FERROAN_OAR_SAVE_ORACLE", &dll)
        .args([
            "test",
            "-p",
            "ferroan-scene",
            "--lib",
            "oar::save_bodies::tests::pin_loads_the_member_ferroan_wrote",
            "--",
            "--exact",
            "--nocapture",
        ]);
    println!(
        "$ cargo test -p ferroan-scene --lib oar::save_bodies::tests::pin_loads_the_member_ferroan_wrote"
    );
    match command.output() {
        Ok(output) => {
            let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                eprintln!(
                    "oracle: the D180 load proof exited with {}: {stderr}",
                    output.status
                );
                return ExitCode::FAILURE;
            }
            // `cargo test` exits 0 when its filter matches no test, and the
            // test's own env-gate skip path also passes, so the status alone
            // proves nothing: require the harness's line for the exact test
            // (up to its result word — under `--nocapture` the test's own
            // stdout can land between the prefix and the word, so the full
            // contiguous line is not a contract), the sentinel the test
            // prints once the archive is written and before the oracle runs,
            // and a one-test pass count. A failed test leaves the sentinel
            // but not the pass count, and the status check above already
            // refuses a non-zero run.
            let proof_ran = stdout
                .contains("oar::save_bodies::tests::pin_loads_the_member_ferroan_wrote ... ")
                && stdout.contains("oar-save load proof:")
                && stdout.contains("test result: ok. 1 passed");
            if proof_ran {
                // Show the captured run: the verify log carries the proof
                // itself — the sentinel and the test's own line — not only
                // the exit code.
                print!("{stdout}");
                ExitCode::SUCCESS
            } else {
                eprintln!(
                    "oracle: the D180 load proof did not run — its output lacks the test's own line, the proof sentinel or a pass:"
                );
                eprint!("{stdout}");
                ExitCode::FAILURE
            }
        }
        Err(error) => {
            eprintln!("oracle: could not run the D180 load proof: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run_inner(name: &str, project: &str, fixtures: &str, writing: bool) -> Result<(), String> {
    run_inner_doc(name, project, fixtures, None, writing)
}

fn run_inner_doc(
    name: &str,
    project: &str,
    fixtures: &str,
    doc: Option<&str>,
    writing: bool,
) -> Result<(), String> {
    let root = crate::repo_root();
    scrub_scratch_clone(&root);
    let reference =
        crate::http_oracle::reference_root().and_then(crate::oracle_reference::prepare)?;
    let revision = crate::http_oracle::pinned_and_checked(&root, &reference)?;
    let artifacts = root.join(format!(".scratch/{name}-oracle/artifacts"));
    fs::create_dir_all(&artifacts).map_err(|error| error.to_string())?;
    let project = root.join(format!("tools/{name}-oracle/{project}.csproj"));
    if !dotnet(&root, &reference, &artifacts, &project, "build", false, &[]) {
        return Err(after_failure(&reference, "C# build failed"));
    }
    restore_clone(&reference)?;
    let action = if writing { "generate" } else { "verify" };
    let mut args = vec![
        action.to_owned(),
        root.join("fixtures").join(fixtures).display().to_string(),
        "--revision".into(),
        revision,
    ];
    if let Some(doc) = doc {
        args.push("--doc".into());
        args.push(doc.to_owned());
    }
    if !dotnet(&root, &reference, &artifacts, &project, "run", true, &args) {
        return Err(after_failure(&reference, "C# observations failed"));
    }
    restore_clone(&reference)?;
    Ok(())
}

/// Build one oracle and run an action that is neither `generate` nor `verify`.
///
/// [`run`] always ends in the fixture directory and the revision. The IAR save's
/// cross-direction check hands the oracle a directory of archives Ferroan wrote
/// and a file to record the trees the pin places from them, which is neither, and
/// the build it needs is the same one `run` would do.
pub fn run_action(name: &str, project: &str, program_args: &[String]) -> ExitCode {
    match run_action_inner(name, project, program_args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("oracle: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run_action_inner(name: &str, project: &str, program_args: &[String]) -> Result<(), String> {
    let root = crate::repo_root();
    scrub_scratch_clone(&root);
    let reference =
        crate::http_oracle::reference_root().and_then(crate::oracle_reference::prepare)?;
    // The pin is checked even though the action takes no revision: an oracle
    // built against another checkout would record trees nothing can compare.
    crate::http_oracle::pinned_and_checked(&root, &reference)?;
    let artifacts = root.join(format!(".scratch/{name}-oracle/artifacts"));
    fs::create_dir_all(&artifacts).map_err(|error| error.to_string())?;
    let project = root.join(format!("tools/{name}-oracle/{project}.csproj"));
    if !dotnet(&root, &reference, &artifacts, &project, "build", false, &[]) {
        return Err(after_failure(&reference, "C# build failed"));
    }
    restore_clone(&reference)?;
    if !dotnet(
        &root,
        &reference,
        &artifacts,
        &project,
        "run",
        true,
        program_args,
    ) {
        return Err(after_failure(&reference, "C# observations failed"));
    }
    restore_clone(&reference)?;
    Ok(())
}

fn after_failure(reference: &Path, message: &str) -> String {
    match restore_clone(reference) {
        Ok(()) => message.to_owned(),
        Err(error) => format!("{message}; {error}"),
    }
}

/// Drop build dirt in the task-owned clone. The reference checkout is not touched.
fn scrub_scratch_clone(root: &Path) {
    let checkout = root.join(".scratch/oracle-sources/OpenSim-Tranquillity");
    if !checkout.join(".git").is_dir() {
        return;
    }
    let _ = git(&checkout, &["checkout", "--", "."]);
    let _ = git(&checkout, &["clean", "-fd"]);
}

fn restore_clone(reference: &Path) -> Result<(), String> {
    let checkout = reference.join("OpenSim-Tranquillity");
    if !checkout.join(".git").is_dir() {
        return Ok(());
    }
    let status = git(&checkout, &["status", "--porcelain"])?;
    if status.is_empty() {
        return Ok(());
    }
    eprintln!("oracle: restoring scratch clone edits:\n{status}");
    git(&checkout, &["checkout", "--", "."])?;
    git(&checkout, &["clean", "-fd"])?;
    let status = git(&checkout, &["status", "--porcelain"])?;
    if status.is_empty() {
        Ok(())
    } else {
        Err(format!("oracle clone stayed dirty:\n{status}"))
    }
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
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// `NBGV_SetCloudBuildVersionVars=false` skips the target that appends to
/// `GITHUB_ENV`. Removing the variable is not enough while `GITHUB_ACTIONS` is set.
fn build_properties() -> [&'static str; 5] {
    [
        "-p:UseArtifactsOutput=true",
        "-p:GeneratePackageOnBuild=false",
        "-p:ContinuousIntegrationBuild=true",
        "-p:UseSharedCompilation=false",
        crate::dotnet_ci::CLOUD_BUILD_VERSION_VARS_OFF,
    ]
}

fn configure_dotnet(command: &mut Command) {
    crate::dotnet_ci::shield(command);
}

fn dotnet(
    root: &Path,
    reference: &Path,
    artifacts: &Path,
    project: &Path,
    action: &str,
    no_build: bool,
    program_args: &[String],
) -> bool {
    let mut command = crate::dotnet_ci::command("dotnet");
    command.current_dir(root).arg(action);
    configure_dotnet(&mut command);
    if action == "run" {
        command.arg("--project").arg(project);
    } else {
        command.arg(project);
    }
    command
        .arg("-c")
        .arg("Release")
        .arg("--verbosity")
        .arg("minimal")
        .arg(format!("-p:FerroanRef={}", reference.display()))
        .args(build_properties())
        .arg(format!("-p:ArtifactsPath={}", artifacts.display()));
    if no_build {
        command.arg("--no-build");
    }
    if action == "build" {
        // One MSBuild node, as in raw32: with parallel nodes two builds of OpenSim.Region.CoreModules
        // wrote the same `deps.json` under the artifacts layout and the load-oar-options build failed
        // with MSB4018 ("being used by another process").
        command.arg("-m:1");
    }
    if !program_args.is_empty() {
        command.arg("--");
        command.args(program_args);
    }
    let shown = project.strip_prefix(root).unwrap_or(project).display();
    if program_args.is_empty() {
        let nodes = if action == "build" { " -m:1" } else { "" };
        println!("$ dotnet {action} -c Release{nodes} {shown}");
    } else {
        println!(
            "$ dotnet {action} -c Release {shown} -- {}",
            program_args.join(" ")
        );
    }
    match command.status() {
        Ok(status) if status.success() => true,
        Ok(status) => {
            eprintln!("oracle: dotnet exited with {status}");
            false
        }
        Err(error) => {
            eprintln!(
                "oracle: could not run dotnet (the .NET SDK is required for these fixtures): {error}"
            );
            false
        }
    }
}

/// `sit-oracle verify` plus the package-version gate. The oracle's csproj
/// records the `UtopiaSkye.OpenMetaverse` version the pin's
/// `Directory.Build.props` referenced when the layout facts were read, and a
/// pin move that takes the package elsewhere must fail here — the recorded
/// bytes are the old package's — until the csproj and the record move with
/// it. The sit-height oracle needs no such gate: it compiles the pin's own
/// `AvatarAppearance` through its `ProjectReference`, so a pin move flows
/// into the build and the fixture's revision header stops `verify`.
pub fn run_sit_oracle_verify() -> ExitCode {
    let root = crate::repo_root();
    match sit_oracle_versions(&root) {
        Ok(()) => {}
        Err(error) => {
            eprintln!("sit-oracle: {error}");
            return ExitCode::FAILURE;
        }
    }
    // The tool's directory is `tools/sit-oracle`, and `run` appends
    // `-oracle` to the name it is given — so the name is `sit`. The
    // fixture directory that rides along (`fixtures/sit`) is one the
    // oracle never reads: its recorded facts are the assertions in
    // Program.cs, and the revision travels in the argument it echoes.
    run("sit", "SitOracle", false)
}

/// The pin's and the oracle's recorded `UtopiaSkye.OpenMetaverse` versions,
/// read from the reference checkout and the csproj, compared.
fn sit_oracle_versions(root: &Path) -> Result<(), String> {
    let reference = crate::http_oracle::reference_root()?;
    let props = reference.join("OpenSim-Tranquillity/Directory.Build.props");
    let pin_text =
        fs::read_to_string(&props).map_err(|error| format!("{}: {error}", props.display()))?;
    let csproj = root.join("tools/sit-oracle/SitOracle.csproj");
    let oracle_text =
        fs::read_to_string(&csproj).map_err(|error| format!("{}: {error}", csproj.display()))?;
    sit_version_agreement(&pin_text, &oracle_text)
}

/// [`sit_version_agreement`] on the two files' text: `Ok(())` when the pin
/// and the oracle record the same version, the mismatch naming both.
fn sit_version_agreement(pin_props: &str, oracle_csproj: &str) -> Result<(), String> {
    let pin_version = package_version(pin_props, "UtopiaSkye.OpenMetaverse").ok_or(
        "the pin's Directory.Build.props carries no UtopiaSkye.OpenMetaverse PackageReference",
    )?;
    let recorded = package_version(oracle_csproj, "UtopiaSkye.OpenMetaverse")
        .ok_or("tools/sit-oracle/SitOracle.csproj records no UtopiaSkye.OpenMetaverse version")?;
    if pin_version != recorded {
        return Err(format!(
            "the pin references UtopiaSkye.OpenMetaverse {pin_version} and the oracle records \
             {recorded}: update the csproj and re-run the oracle to re-record the layout facts \
             before it gates again"
        ));
    }
    Ok(())
}

/// One `PackageReference`'s `Version` for `include`, or `None`. The quoted
/// `Include` keeps a `.Types` sibling out of the match, and both files write
/// the element on one line.
fn package_version(text: &str, include: &str) -> Option<String> {
    let needle = format!("Include=\"{include}\"");
    for line in text.lines() {
        let Some(start) = line.find(&needle) else {
            continue;
        };
        let after = &line[start + needle.len()..];
        let version_at = after.find("Version=\"")?;
        let value = &after[version_at + "Version=\"".len()..];
        let end = value.find('"')?;
        return Some(value[..end].to_owned());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cloud_build_version_vars_are_off_and_github_env_is_removed() {
        assert!(build_properties().contains(&"-p:NBGV_SetCloudBuildVersionVars=false"));
        let mut command = Command::new("true");
        command.env("GITHUB_ENV", "/runner/set_env");
        configure_dotnet(&mut command);
        assert!(
            command
                .get_envs()
                .any(|(key, value)| key == "GITHUB_ENV" && value.is_none())
        );
    }

    #[test]
    fn the_package_scan_reads_the_include_it_names() {
        let text = "<ItemGroup>\n\
            \x20 <PackageReference Include=\"UtopiaSkye.OpenMetaverse.Types\" Version=\"9.9.9\" />\n\
            \x20 <PackageReference Include=\"UtopiaSkye.OpenMetaverse\" Version=\"1.2.9\" />\n\
            </ItemGroup>";
        assert_eq!(
            package_version(text, "UtopiaSkye.OpenMetaverse").as_deref(),
            Some("1.2.9")
        );
        assert_eq!(
            package_version(text, "UtopiaSkye.OpenMetaverse.Types").as_deref(),
            Some("9.9.9")
        );
        assert_eq!(package_version(text, "Nini.Core"), None);
    }

    #[test]
    fn a_pin_that_moves_the_package_fails_the_sit_oracle_gate() {
        let pin = "<Project><ItemGroup>\n  <PackageReference Include=\"UtopiaSkye.OpenMetaverse\" Version=\"1.3.0\" />\n</ItemGroup></Project>";
        let oracle = "<Project><ItemGroup>\n  <PackageReference Include=\"UtopiaSkye.OpenMetaverse\" Version=\"1.2.9\" />\n  <PackageReference Include=\"UtopiaSkye.OpenMetaverse.Types\" Version=\"1.2.9\" />\n</ItemGroup></Project>";
        let error = sit_version_agreement(pin, oracle).expect_err("a moved package must fail");
        assert!(
            error.contains("1.3.0"),
            "the message names the pin's version: {error}"
        );
        assert!(
            error.contains("1.2.9"),
            "the message names the recorded version: {error}"
        );
        assert!(sit_version_agreement(pin, pin).is_ok());
        assert!(sit_version_agreement("<Project/>", oracle).is_err());
        assert!(sit_version_agreement(pin, "<Project/>").is_err());
    }
}

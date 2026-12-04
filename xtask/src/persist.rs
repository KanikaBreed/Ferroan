// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Compare a Pin9 SQLite store with the Ferroan writer.
//!
//! The oracle seeds one linkset and the default parcel, then reads that file.
//! Ferroan loads the objects, writes them into a second schema-initialised
//! file with the default parcel, and the oracle reads that file. Remove is
//! checked in both directions. The two sides never open one file together.

use std::fs;
use std::path::Path;
use std::process::{Command, ExitCode};

use ferroan_db::{Backend, Pool};
use ferroan_scene::{
    BACKUP_COPY_TICKS, DefaultParcel, column_dump, load_objects, remove_group, save_groups,
    stamp_backup_copy, store_default_parcel_if_absent,
};
use sha2::{Digest, Sha256};
use uuid::Uuid;

const PIN: &str = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";
const REGION: &str = "00000000-0000-0000-0000-000000000074";
const OWNER: &str = "00000000-0000-0000-0000-000000000210";
const PARCEL: &str = "00000000-0000-0000-0000-0000000000c1";
const CLAIM: i32 = 1_700_000_000;

pub fn verify() -> ExitCode {
    run(false)
}

pub fn generate() -> ExitCode {
    run(true)
}

fn run(generate: bool) -> ExitCode {
    match run_inner(generate) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("persist: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run_inner(generate: bool) -> Result<(), String> {
    let root = crate::repo_root();
    scrub_scratch_clone(&root);
    let reference =
        crate::http_oracle::reference_root().and_then(crate::oracle_reference::prepare)?;
    let revision = crate::http_oracle::pinned_and_checked(&root, &reference)?;
    if revision != PIN {
        return Err(format!("pin is {revision}, expected {PIN}"));
    }
    let artifacts = root.join(".scratch/persist-oracle/artifacts");
    fs::create_dir_all(&artifacts).map_err(|error| error.to_string())?;
    let project = root.join("tools/persist-oracle/PersistOracle.csproj");
    let built = dotnet(&root, &reference, &artifacts, &project, "build", false, &[])?;
    if !built.status.success() {
        let stdout = String::from_utf8_lossy(&built.stdout);
        let stderr = String::from_utf8_lossy(&built.stderr);
        return Err(after_failure(
            &reference,
            &format!(
                "C# build failed\n{}\n{}",
                tail(stdout.trim()),
                tail(stderr.trim())
            ),
        ));
    }
    restore_clone(&reference)?;

    let work = root.join(".scratch/persist-swap");
    if work.exists() {
        fs::remove_dir_all(&work).map_err(|error| error.to_string())?;
    }
    fs::create_dir_all(&work).map_err(|error| error.to_string())?;
    let seeded = work.join("seeded.db");
    let rewritten = work.join("rewritten.db");
    let removed_by_csharp = work.join("removed-csharp.db");
    let removed_by_rust = work.join("removed-rust.db");

    oracle(
        &root,
        &reference,
        &artifacts,
        &project,
        "schema",
        &rewritten,
        &[],
    )?;
    let seeded_snapshot = oracle(
        &root,
        &reference,
        &artifacts,
        &project,
        "write",
        &seeded,
        &[],
    )?;
    check_snapshot(&seeded_snapshot, 1, true)?;

    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| error.to_string())?
        .block_on(rewrite(&seeded, &rewritten))?;
    let rewritten_snapshot = oracle(
        &root,
        &reference,
        &artifacts,
        &project,
        "read",
        &rewritten,
        &[],
    )?;
    if rewritten_snapshot != seeded_snapshot {
        return Err(differ(
            "Ferroan rewrite",
            &seeded_snapshot,
            &rewritten_snapshot,
            &work,
        ));
    }
    let seeded_columns = block_on(dump_store(&seeded))?;
    let rewritten_columns = block_on(dump_store(&rewritten))?;
    if seeded_columns != rewritten_columns {
        return Err(differ(
            "Ferroan column dump",
            &seeded_columns,
            &rewritten_columns,
            &work,
        ));
    }
    let edited_csharp = work.join("edited-csharp.db");
    let edited_rust = work.join("edited-rust.db");
    fs::copy(&seeded, &edited_csharp).map_err(|error| error.to_string())?;
    fs::copy(&seeded, &edited_rust).map_err(|error| error.to_string())?;
    let ticks = BACKUP_COPY_TICKS.to_string();
    oracle(
        &root,
        &reference,
        &artifacts,
        &project,
        "edit",
        &edited_csharp,
        &[ticks],
    )?;
    block_on(dirty_save(&edited_rust))?;
    let csharp_edit = block_on(dump_store(&edited_csharp))?;
    let rust_edit = block_on(dump_store(&edited_rust))?;
    if csharp_edit != rust_edit {
        return Err(differ(
            "Ferroan dirty save",
            &csharp_edit,
            &rust_edit,
            &work,
        ));
    }

    fs::copy(&seeded, &removed_by_csharp).map_err(|error| error.to_string())?;
    let csharp_removed = oracle(
        &root,
        &reference,
        &artifacts,
        &project,
        "remove",
        &removed_by_csharp,
        &[],
    )?;
    check_snapshot(&csharp_removed, 0, false)?;

    oracle(
        &root,
        &reference,
        &artifacts,
        &project,
        "schema",
        &removed_by_rust,
        &[],
    )?;
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| error.to_string())?
        .block_on(rewrite_then_remove(&seeded, &removed_by_rust))?;
    let rust_removed = oracle(
        &root,
        &reference,
        &artifacts,
        &project,
        "read",
        &removed_by_rust,
        &[],
    )?;
    if rust_removed != csharp_removed {
        return Err(differ(
            "Ferroan remove",
            &csharp_removed,
            &rust_removed,
            &work,
        ));
    }
    restore_clone(&reference)?;
    if generate {
        write_fixture(&root, &seeded_snapshot, &revision, &seeded, &csharp_edit)?;
        println!("persist: wrote fixture for Pin9 {revision}");
    } else {
        check_fixture(&root, &seeded_snapshot, &revision, &seeded, &csharp_edit)?;
        println!("persist: fixture matches Pin9 {revision}");
    }
    Ok(())
}

async fn rewrite(source: &Path, destination: &Path) -> Result<(), String> {
    let groups = load_closed(source).await?;
    let pool = open_store(destination).await?;
    let region = id(REGION)?;
    save_groups(&pool, region, &groups)
        .await
        .map_err(|error| error.to_string())?;
    let parcel = default_parcel()?;
    store_default_parcel_if_absent(&pool, region, &parcel)
        .await
        .map_err(|error| error.to_string())?;
    store_default_parcel_if_absent(&pool, region, &parcel)
        .await
        .map_err(|error| error.to_string())?;
    pool.close().await;
    Ok(())
}

async fn rewrite_then_remove(source: &Path, destination: &Path) -> Result<(), String> {
    let groups = load_closed(source).await?;
    let root = groups
        .first()
        .and_then(|group| group.parts.first())
        .map(|part| part.uuid)
        .ok_or_else(|| "loaded linkset has no root".to_owned())?;
    let pool = open_store(destination).await?;
    let region = id(REGION)?;
    save_groups(&pool, region, &groups)
        .await
        .map_err(|error| error.to_string())?;
    let parcel = default_parcel()?;
    store_default_parcel_if_absent(&pool, region, &parcel)
        .await
        .map_err(|error| error.to_string())?;
    remove_group(&pool, region, root)
        .await
        .map_err(|error| error.to_string())?;
    pool.close().await;
    Ok(())
}

async fn dirty_save(path: &Path) -> Result<(), String> {
    let pool = open_store(path).await?;
    let region = id(REGION)?;
    let mut groups = load_objects(&pool, region)
        .await
        .map_err(|error| error.to_string())?;
    pool.close().await;
    let group = groups
        .first_mut()
        .ok_or_else(|| "loaded linkset has no group".to_owned())?;
    let root_crc = group
        .parts
        .first()
        .map(|part| part.pseudo_crc)
        .ok_or_else(|| "loaded linkset has no root".to_owned())?;
    let child_crc = group
        .parts
        .get(1)
        .map(|part| part.pseudo_crc)
        .ok_or_else(|| "loaded linkset has no child".to_owned())?;
    if root_crc != Some(7401) || child_crc != Some(7402) {
        return Err(format!(
            "live backup copy started from {root_crc:?} and {child_crc:?}"
        ));
    }
    group
        .parts
        .first_mut()
        .ok_or_else(|| "loaded linkset has no root".to_owned())?
        .name = "edited root".to_owned();
    stamp_backup_copy(group, || BACKUP_COPY_TICKS);
    let pool = open_store(path).await?;
    save_groups(&pool, region, &groups)
        .await
        .map_err(|error| error.to_string())?;
    pool.close().await;
    Ok(())
}

async fn dump_store(path: &Path) -> Result<String, String> {
    let pool = open_store(path).await?;
    let dump = column_dump(&pool)
        .await
        .map_err(|error| error.to_string())?;
    pool.close().await;
    Ok(dump)
}

fn block_on<T>(future: impl std::future::Future<Output = Result<T, String>>) -> Result<T, String> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| error.to_string())?
        .block_on(future)
}

async fn load_closed(path: &Path) -> Result<Vec<ferroan_scene::ObjectGroup>, String> {
    let pool = open_store(path).await?;
    let groups = load_objects(&pool, id(REGION)?)
        .await
        .map_err(|error| error.to_string())?;
    pool.close().await;
    Ok(groups)
}

async fn open_store(path: &Path) -> Result<Pool, String> {
    let connection = format!("Data Source={};Version=3", path.display());
    Pool::open(Backend::Sqlite, &connection, &["RegionStore"])
        .await
        .map_err(|error| error.to_string())
}

fn default_parcel() -> Result<DefaultParcel, String> {
    Ok(DefaultParcel {
        id: id(PARCEL)?,
        owner: id(OWNER)?,
        claim_date: CLAIM,
        local_id: 1,
    })
}

fn id(text: &str) -> Result<Uuid, String> {
    Uuid::parse_str(text).map_err(|error| format!("uuid {text}: {error}"))
}

fn check_snapshot(text: &str, objects: usize, child_note: bool) -> Result<(), String> {
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|error| format!("snapshot json: {error}"))?;
    let stored = value
        .get("objects")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| "snapshot has no objects array".to_owned())?;
    if stored.len() != objects {
        return Err(format!(
            "snapshot has {} objects, expected {objects}",
            stored.len()
        ));
    }
    let land = value
        .get("land")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| "snapshot has no land array".to_owned())?;
    if land.len() != 1 {
        return Err(format!("snapshot has {} land rows, expected 1", land.len()));
    }
    let access = value
        .get("access")
        .and_then(serde_json::Value::as_i64)
        .ok_or_else(|| "snapshot has no access count".to_owned())?;
    if access != 0 {
        return Err(format!("snapshot access count is {access}"));
    }
    if !child_note {
        return Ok(());
    }
    let parts = stored
        .first()
        .and_then(|group| group.get("parts"))
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| "snapshot linkset has no parts".to_owned())?;
    if parts.len() != 2 {
        return Err(format!(
            "snapshot linkset has {} parts, expected 2",
            parts.len()
        ));
    }
    let mut found = false;
    for part in parts {
        let Some(items) = part.get("items").and_then(serde_json::Value::as_array) else {
            continue;
        };
        found |= items
            .iter()
            .any(|item| item.get("name").and_then(serde_json::Value::as_str) == Some("child-note"));
    }
    if found {
        Ok(())
    } else {
        Err("snapshot child inventory has no child-note".to_owned())
    }
}

struct FixtureText {
    snapshot: String,
    digest: String,
    revision: String,
    columns: String,
    readme: String,
}

fn fixture_text(snapshot: &str, revision: &str, edited_columns: &str) -> FixtureText {
    let snapshot = format!("{snapshot}\n");
    let digest = format!("{}\n", sha256_hex(snapshot.as_bytes()));
    FixtureText {
        snapshot,
        digest,
        revision: format!("{revision}\n"),
        columns: edited_columns.to_owned(),
        readme: fixture_readme(),
    }
}

fn fixture_readme() -> String {
    "\
# Persist fixture

`snapshot.json` is the Pin9 `LoadObjects` and `LoadLandObjects` snapshot of one seeded linkset and the default parcel. `digest.txt` is the SHA-256 of that file, including its trailing newline. `revision.txt` is the Tranquillity pin that produced it.

`seeded.db` is that linkset as Pin9 `StoreObject` wrote it. `edited-columns.txt` is `quote()` of every column of `prims`, `primshapes`, `primitems`, `land` and `landaccesslist` after Pin9 loads that file, sets the root name to `edited root`, and assigns every part's `PseudoCRC` to the low 32 bits of one shared UTC tick count, then stores the group and its task inventory. A REAL whose `%!.15g` text does not read back exactly is written as its shortest exact digits in `quote()`'s `d.ddde-XX` form instead of SQLite's `%!.20e` fallback, whose digits differ between x86 Linux and macOS or Windows. A Ferroan save of the same edit matches that text. That shared stamp is the `edit` comparison. A live backup samples the clock inside each part copy and leaves the live stored revision unchanged.

The linkset is a parent and a child. The child's task inventory holds a notecard named `child-note`. The parcel is the 256 m whole-region parcel: 512 bytes of `0xFF`, area 65536, local id 1, and no access row. A removed group is absent from a second snapshot and the parcel remains. That second snapshot is checked by `cargo xtask persist verify` and is not stored here.

`cargo test -p xtask --bin xtask the_persist_fixture_matches_pin9` checks the digest. `cargo xtask persist verify` compares these files with a fresh Pin9 run and does not replace them. `cargo xtask persist generate` writes them. The build uses `.scratch/oracle-sources` and `.scratch/persist-oracle/artifacts`.
"
    .to_owned()
}

fn write_fixture(
    root: &Path,
    snapshot: &str,
    revision: &str,
    seeded: &Path,
    edited_columns: &str,
) -> Result<(), String> {
    let dir = root.join("fixtures/persist");
    fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let text = fixture_text(snapshot, revision, edited_columns);
    fs::write(dir.join("snapshot.json"), &text.snapshot).map_err(|error| error.to_string())?;
    fs::write(dir.join("digest.txt"), &text.digest).map_err(|error| error.to_string())?;
    fs::write(dir.join("revision.txt"), &text.revision).map_err(|error| error.to_string())?;
    fs::copy(seeded, dir.join("seeded.db")).map_err(|error| error.to_string())?;
    fs::write(dir.join("edited-columns.txt"), &text.columns).map_err(|error| error.to_string())?;
    fs::write(dir.join("README.md"), &text.readme).map_err(|error| error.to_string())?;
    Ok(())
}

fn check_fixture(
    root: &Path,
    snapshot: &str,
    revision: &str,
    seeded: &Path,
    edited_columns: &str,
) -> Result<(), String> {
    let dir = root.join("fixtures/persist");
    let text = fixture_text(snapshot, revision, edited_columns);
    let seeded_bytes = fs::read(seeded).map_err(|error| error.to_string())?;
    compare_named(&dir, "snapshot.json", text.snapshot.as_bytes())?;
    compare_named(&dir, "digest.txt", text.digest.as_bytes())?;
    compare_named(&dir, "revision.txt", text.revision.as_bytes())?;
    compare_named(&dir, "seeded.db", &seeded_bytes)?;
    compare_named(&dir, "edited-columns.txt", text.columns.as_bytes())?;
    compare_named(&dir, "README.md", text.readme.as_bytes())?;
    Ok(())
}

fn compare_named(dir: &Path, name: &str, expected: &[u8]) -> Result<(), String> {
    let path = dir.join(name);
    let found = fs::read(&path).map_err(|error| format!("{name}: {error}"))?;
    if found == expected {
        return Ok(());
    }
    Err(format!(
        "{name} differs from the fresh Pin9 result ({} bytes and {} bytes)",
        expected.len(),
        found.len()
    ))
}

fn differ(label: &str, left: &str, right: &str, dir: &Path) -> String {
    let left_path = dir.join("left.json");
    let right_path = dir.join("right.json");
    let _ = fs::write(&left_path, left);
    let _ = fs::write(&right_path, right);
    format!(
        "{label}: snapshots differ ({} bytes and {} bytes). Compared files are under .scratch/persist-swap",
        left.len(),
        right.len()
    )
}

fn oracle(
    root: &Path,
    reference: &Path,
    artifacts: &Path,
    project: &Path,
    action: &str,
    database: &Path,
    extra: &[String],
) -> Result<String, String> {
    let mut args = vec![action.to_owned(), database.display().to_string()];
    args.extend(extra.iter().cloned());
    let output = dotnet(root, reference, artifacts, project, "run", true, &args)?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(after_failure(
            reference,
            &format!("oracle {action} failed: {}", tail(stderr.trim())),
        ));
    }
    restore_clone(reference)?;
    if action == "schema" || action == "edit" {
        return Ok(String::new());
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let snapshot = stdout.trim();
    if snapshot.is_empty() || snapshot.lines().count() != 1 {
        return Err(format!("oracle {action} did not print one snapshot line"));
    }
    Ok(snapshot.to_owned())
}

fn sha256_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let digest = Sha256::digest(bytes);
    let mut text = String::with_capacity(digest.len() * 2);
    for byte in digest {
        text.push(char::from(HEX[usize::from(byte >> 4)]));
        text.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    text
}

fn tail(text: &str) -> &str {
    const LIMIT: usize = 4_000;
    if text.len() <= LIMIT {
        return text;
    }
    let start = text.len() - LIMIT;
    let aligned = text
        .char_indices()
        .map(|(index, _)| index)
        .find(|index| *index >= start)
        .unwrap_or(text.len());
    &text[aligned..]
}

fn after_failure(reference: &Path, message: &str) -> String {
    match restore_clone(reference) {
        Ok(()) => message.to_owned(),
        Err(error) => format!("{message}; {error}"),
    }
}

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
    eprintln!("persist: restoring scratch clone edits:\n{status}");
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

fn build_properties() -> [&'static str; 5] {
    [
        "-p:UseArtifactsOutput=true",
        "-p:GeneratePackageOnBuild=false",
        "-p:ContinuousIntegrationBuild=true",
        "-p:UseSharedCompilation=false",
        crate::dotnet_ci::CLOUD_BUILD_VERSION_VARS_OFF,
    ]
}

fn dotnet(
    root: &Path,
    reference: &Path,
    artifacts: &Path,
    project: &Path,
    action: &str,
    no_build: bool,
    program_args: &[String],
) -> Result<std::process::Output, String> {
    let mut command = crate::dotnet_ci::command("dotnet");
    command.current_dir(root).arg(action);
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
    if !program_args.is_empty() {
        command.arg("--");
        command.args(program_args);
    }
    let shown = project.strip_prefix(root).unwrap_or(project);
    if program_args.is_empty() {
        println!("$ dotnet {action} -c Release {}", shown.display());
    } else {
        let action_name = program_args.first().map(String::as_str).unwrap_or("");
        println!(
            "$ dotnet {action} -c Release {} -- {action_name} <database>",
            shown.display()
        );
    }
    command
        .output()
        .map_err(|error| format!("could not run dotnet: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_persist_fixture_matches_pin9() {
        let root = crate::repo_root();
        let dir = root.join("fixtures/persist");
        let snapshot = fs::read(dir.join("snapshot.json")).expect("persist snapshot");
        let digest = fs::read_to_string(dir.join("digest.txt")).expect("persist digest");
        assert_eq!(sha256_hex(&snapshot), digest.trim());
        let revision = fs::read_to_string(dir.join("revision.txt")).expect("persist revision");
        assert_eq!(revision.trim(), PIN);
        let value: serde_json::Value = serde_json::from_slice(&snapshot).expect("persist json");
        assert_eq!(value["objects"].as_array().map(Vec::len), Some(1));
        assert_eq!(value["land"].as_array().map(Vec::len), Some(1));
        assert_eq!(value["access"].as_i64(), Some(0));
        let parts = value["objects"][0]["parts"].as_array().expect("parts");
        assert_eq!(parts.len(), 2);
        let found = parts.iter().any(|part| {
            part["items"]
                .as_array()
                .is_some_and(|items| items.iter().any(|item| item["name"] == "child-note"))
        });
        assert!(found);
    }

    #[test]
    fn a_changed_column_dump_fails_without_replacing_it() {
        let dir = std::env::temp_dir().join(format!(
            "ferroan-persist-compare-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("edited-columns.txt");
        fs::write(&path, b"expected\n").unwrap();
        assert!(compare_named(&dir, "edited-columns.txt", b"expected\n").is_ok());
        fs::write(&path, b"corrupt\n").unwrap();
        let error = compare_named(&dir, "edited-columns.txt", b"expected\n").unwrap_err();
        assert!(error.contains("edited-columns"), "{error}");
        assert_eq!(fs::read(&path).unwrap(), b"corrupt\n");
        let _ = fs::remove_dir_all(dir);
    }
}

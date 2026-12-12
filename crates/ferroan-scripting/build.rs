// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Obtains the pinned SLua sources and builds them under `OUT_DIR` (D151).
//!
//! Nothing from the engine is committed. The default is GitHub's archive of
//! the pinned commit. `FERROAN_SLUA_ARCHIVE` is a local copy of that archive.
//! A clean checkout at `$FERROAN_REF/slua` may supply the same files through
//! `git archive` of the pin. The build never runs inside that checkout.
//!
//! The sources fingerprint is SHA-256 over the sorted relative paths and
//! contents of the files this build compiles. For each path, in order, the
//! hash takes the path's UTF-8 bytes, a zero byte, then the file's bytes.
//! The compiled set is the `target_sources` of `Luau.Common`, `Luau.Ast`,
//! `Luau.Bytecode`, `Luau.Compiler`, `Luau.VM`, `Luau.LSLBuiltins` and
//! `Luau.Executor`, the `libtailslide` sources (including the checked-in
//! scanner and parser), `builtins.txt` and `LSLBuiltins/src/builtins_embedded.h.in`.
//!
//! Ferroan patches that pinned tree (D167, Q418 and Q548; Q481 added the two
//! `ll*` files). The engine is built from a copy, `slua-patched`, never from
//! the pristine `slua-src` the sources fingerprint checks. The copy takes the
//! two unified diffs [`PATCH_DIFFS`] lists, each applied strictly (every
//! context and removed line must match at the hunk's own line, with no fuzz),
//! and the declaration files among [`PATCH_FILES`] — `ossl-builtins.txt`
//! carrying the `os*`, `iw*` and `bot*` signatures — appended to
//! `builtins.txt`.
//! The patch fingerprint is SHA-256 over all four in the same
//! path-and-bytes form, in the order [`PATCH_FILES`] lists them. Either
//! fingerprint not matching stops the build. The build also writes
//! `ferroan_ossl_forms.inc` from the declarations for the shim.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use sha2::{Digest, Sha256};

include!("archive_mri.rs");

// The host-binding scan and generators of Q432b, shared with
// tests/bindings_generated.rs so the artifacts under OUT_DIR cannot drift
// from the sources they are generated from.
mod bindings_gen {
    include!("bindings_gen.rs");
}

/// `docs/REFERENCES.md` pins `secondlife/slua` here.
const PIN: &str = "a02d459aa0cb64a4c2b3dd4d841e67ba4a01d9b1";

/// SHA-256 of the compiled sources at `PIN`. Moving the pin changes this.
const SOURCES_FINGERPRINT: &str =
    "bc0f0eb932ea37ae6c5f37ef6b488fbcf6c5a1264386d6bdbc4533f2dd727f22";

/// The patch files, under `slua-patch/` in this crate, in fingerprint order.
const PATCH_FILES: &[&str] = &[
    "ossl-builtins.txt",
    "ll-builtins.txt",
    "ossl-routing.patch",
    "ll-declarations.patch",
];

/// The diffs of [`PATCH_FILES`], applied to the copy in this order, before the
/// declaration files are appended. Each one is a unified diff over paths
/// relative to the slua root.
const PATCH_DIFFS: &[&str] = &["ossl-routing.patch", "ll-declarations.patch"];

/// SHA-256 of [`PATCH_FILES`]. Changing any file changes this.
const PATCH_FINGERPRINT: &str = "1bcd91e957d71e9624c2f20e3bc144857af0be985e12e5adb275a48796996938";

/// The most parameters one OSSL, `iw*` or `bot*` form may declare. Keep equal
/// to `FERROAN_OSSL_MAX_PARAMS` in `src/executor.cpp`.
const OSSL_MAX_PARAMS: usize = 12;

const TARGETS: &[&str] = &[
    "Luau.Common",
    "Luau.Ast",
    "Luau.Bytecode",
    "Luau.Compiler",
    "Luau.VM",
    "Luau.LSLBuiltins",
    "Luau.Executor",
];

struct Fail(String);

impl std::fmt::Debug for Fail {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

fn main() -> Result<(), Fail> {
    println!("cargo:rerun-if-env-changed=FERROAN_SLUA_ARCHIVE");
    println!("cargo:rerun-if-env-changed=FERROAN_REF");
    println!("cargo:rerun-if-env-changed=CMAKE_GENERATOR");
    println!("cargo:rerun-if-env-changed=CARGO_FEATURE_CONFORMANCE");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/executor.cpp");
    println!("cargo:rerun-if-changed=src/ferroan_executor.h");
    for name in PATCH_FILES {
        println!("cargo:rerun-if-changed=slua-patch/{name}");
    }

    let out = env_path("OUT_DIR")?;
    let manifest = env_path("CARGO_MANIFEST_DIR")?;
    generate_bindings(&manifest, &out)?;
    let src = out.join("slua-src");
    let build = out.join("slua-build");
    let source_tag = obtain(&out, &src)?;
    let fingerprint = fingerprint(&src)?;
    if fingerprint != SOURCES_FINGERPRINT {
        eprintln!("slua sources fingerprint mismatch");
        eprintln!("expected: {SOURCES_FINGERPRINT}");
        eprintln!("actual: {fingerprint}");
        return Err(Fail(format!(
            "slua sources fingerprint mismatch\nexpected: {SOURCES_FINGERPRINT}\nactual: {fingerprint}"
        )));
    }

    let patch_fingerprint = patch_fingerprint(&manifest)?;
    if patch_fingerprint != PATCH_FINGERPRINT {
        eprintln!("slua patch fingerprint mismatch");
        eprintln!("expected: {PATCH_FINGERPRINT}");
        eprintln!("actual: {patch_fingerprint}");
        return Err(Fail(format!(
            "slua patch fingerprint mismatch\nexpected: {PATCH_FINGERPRINT}\nactual: {patch_fingerprint}"
        )));
    }
    let patched = out.join("slua-patched");
    prepare_patched(&src, &patched, &manifest, &fingerprint)?;
    write_ossl_forms(&manifest, &out)?;

    let stamp_path = out.join("slua-stamp");
    let mut stamp = format!("{PIN}\n{fingerprint}\n{source_tag}\npatch {patch_fingerprint}\n");
    let os = env::var("CARGO_CFG_TARGET_OS")
        .map_err(|_| Fail("CARGO_CFG_TARGET_OS is unset".to_owned()))?;
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    let layout = host_layout(&os, &target_env)?;
    if let HostKind::WindowsMsvc { static_crt } = layout.kind {
        stamp.push_str(&format!("msvc-cxx-api static_crt={static_crt}\n"));
    }
    let libs_ready = fs::read_to_string(&stamp_path).ok().as_deref() == Some(stamp.as_str())
        && lib_present(&build, layout.vm)
        && lib_present(&build, layout.executor);
    if !libs_ready {
        compile_engine(&patched, &build, &layout)?;
        fs::write(&stamp_path, &stamp)
            .map_err(|error| Fail(format!("could not write stamp: {error}")))?;
    }
    let conformance = env::var_os("CARGO_FEATURE_CONFORMANCE").is_some();
    compile_shim(&layout, &manifest, &patched, &out, conformance)?;
    link_static(&layout, &build, &out)?;
    Ok(())
}

fn env_path(key: &str) -> Result<PathBuf, Fail> {
    match env::var(key) {
        Ok(value) if !value.is_empty() => Ok(PathBuf::from(value)),
        Ok(_) | Err(_) => Err(Fail(format!("{key} is not set"))),
    }
}

fn env_optional(key: &str) -> Option<PathBuf> {
    match env::var(key) {
        Ok(value) if !value.is_empty() => Some(PathBuf::from(value)),
        _ => None,
    }
}

/// Scans `src/bindings` and writes the generated files of Q432b and Q432c
/// under `OUT_DIR`: the C++ include the shim compiles (the ids, the binding
/// fragments, `register_pure` and `register_scene`), the Rust `PURE_*` and
/// `SCENE_*` constants and the Rust dispatches `ferroan_pure_call` and
/// `ferroan_scene_call` include. A repeated id, a repeated name, a second
/// definition of a trampoline or a name registered twice on one table fails
/// the build here, before anything compiles.
fn generate_bindings(manifest: &Path, out: &Path) -> Result<(), Fail> {
    // The generators are included into this script, and the bindings
    // directory is what they scan: an edit to either re-runs the scan.
    println!("cargo:rerun-if-changed=bindings_gen.rs");
    println!("cargo:rerun-if-changed=src/bindings");
    let files = bindings_gen::scan_dir(&manifest.join("src/bindings")).map_err(Fail)?;
    for file in &files {
        println!("cargo:rerun-if-changed=src/bindings/{}", file.file);
    }
    let generated = [
        ("ferroan_bindings.inc", bindings_gen::generate_inc(&files)),
        ("ferroan_pure_ids.rs", bindings_gen::generate_ids(&files)),
        (
            "ferroan_pure_dispatch.rs",
            bindings_gen::generate_dispatch(&files),
        ),
        (
            "ferroan_scene_ids.rs",
            bindings_gen::generate_scene_ids(&files),
        ),
        (
            "ferroan_scene_dispatch.rs",
            bindings_gen::generate_scene_dispatch(&files),
        ),
    ];
    for (name, text) in generated {
        let path = out.join(name);
        fs::write(&path, text)
            .map_err(|error| Fail(format!("could not write {}: {error}", path.display())))?;
    }
    Ok(())
}

fn obtain(out: &Path, src: &Path) -> Result<String, Fail> {
    if src.join("CMakeLists.txt").is_file() && src.join(".ferroan-pin").is_file() {
        let recorded = fs::read_to_string(src.join(".ferroan-pin")).unwrap_or_default();
        if recorded.trim() == PIN {
            return Ok(fs::read_to_string(out.join("slua-source-tag"))
                .unwrap_or_else(|_| "cached".to_string()));
        }
    }
    if src.exists() {
        fs::remove_dir_all(src)
            .map_err(|error| Fail(format!("could not remove old sources: {error}")))?;
    }
    let (archive, tag) = match env_optional("FERROAN_SLUA_ARCHIVE") {
        Some(path) => {
            if !path.is_file() {
                return Err(Fail(format!(
                    "FERROAN_SLUA_ARCHIVE is set but {} is not a file. It must name a local copy of the GitHub archive of {PIN}.",
                    path.display()
                )));
            }
            (path.clone(), format!("archive:{}", path.display()))
        }
        None => match git_archive(out) {
            Some(path) => (path, "git-archive".to_string()),
            None => (download(out)?, "download".to_string()),
        },
    };
    extract(&archive, src)?;
    fs::write(src.join(".ferroan-pin"), PIN)
        .map_err(|error| Fail(format!("could not record pin: {error}")))?;
    fs::write(out.join("slua-source-tag"), &tag)
        .map_err(|error| Fail(format!("could not record source: {error}")))?;
    Ok(tag)
}

fn git_archive(out: &Path) -> Option<PathBuf> {
    let root = env_optional("FERROAN_REF")?;
    let checkout = root.join("slua");
    if !checkout.join(".git").exists() || !usable_checkout(&checkout, out) {
        return None;
    }
    let tar = out.join("slua-git.tar");
    let status = Command::new("git")
        .arg("-C")
        .arg(&checkout)
        .arg("archive")
        .arg("--format=tar")
        .arg("-o")
        .arg(&tar)
        .arg(PIN)
        .status();
    match status {
        Ok(status) if status.success() && tar.is_file() => Some(tar),
        _ => None,
    }
}

/// True when HEAD is the pin and the worktree is clean.
///
/// `git status` refreshes a copy of the index, so the reference checkout's
/// own index is not written.
fn usable_checkout(checkout: &Path, out: &Path) -> bool {
    let head = Command::new("git")
        .arg("-C")
        .arg(checkout)
        .arg("rev-parse")
        .arg("HEAD")
        .output();
    let Ok(head) = head else {
        return false;
    };
    if !head.status.success() {
        return false;
    }
    let text = String::from_utf8_lossy(&head.stdout);
    if text.trim() != PIN {
        return false;
    }
    let index = checkout.join(".git/index");
    let copy = out.join("slua-index-copy");
    if fs::copy(&index, &copy).is_err() {
        return false;
    }
    let status = Command::new("git")
        .arg("-C")
        .arg(checkout)
        .arg("--no-optional-locks")
        .arg("status")
        .arg("--porcelain")
        .env("GIT_INDEX_FILE", &copy)
        .output();
    let Ok(status) = status else {
        return false;
    };
    status.status.success() && status.stdout.is_empty() && status.stderr.is_empty()
}

fn download(out: &Path) -> Result<PathBuf, Fail> {
    let dest = out.join(format!("slua-{PIN}.tar.gz"));
    let url = format!("https://github.com/secondlife/slua/archive/{PIN}.tar.gz");
    let status = Command::new("curl")
        .args([
            "--fail",
            "--location",
            "--silent",
            "--show-error",
            "--retry",
            "3",
            "--max-time",
            "180",
            "--output",
        ])
        .arg(&dest)
        .arg(&url)
        .status();
    match status {
        Ok(code) if code.success() && dest.is_file() => Ok(dest),
        Ok(code) => Err(unavailable(format!(
            "the GitHub archive download exited {code}"
        ))),
        Err(error) => Err(unavailable(format!("could not run curl: {error}"))),
    }
}

fn unavailable(detail: String) -> Fail {
    eprintln!(
        "slua sources are unavailable. Set FERROAN_SLUA_ARCHIVE to a local copy of the GitHub archive of {PIN}, or set FERROAN_REF to the parent of a clean slua checkout at that revision."
    );
    Fail(format!(
        "{detail}. Set FERROAN_SLUA_ARCHIVE to a local copy of the GitHub archive of {PIN}, or set FERROAN_REF to the parent of a clean slua checkout at that revision."
    ))
}

fn extract(archive: &Path, dest: &Path) -> Result<(), Fail> {
    let stage = dest.with_file_name("slua-stage");
    if stage.exists() {
        fs::remove_dir_all(&stage)
            .map_err(|error| Fail(format!("could not clear the extract directory: {error}")))?;
    }
    fs::create_dir_all(&stage)
        .map_err(|error| Fail(format!("could not create the extract directory: {error}")))?;
    let gzip = is_gzip(archive)?;
    let mut cmd = Command::new("tar");
    if gzip {
        cmd.arg("-xzf");
    } else {
        cmd.arg("-xf");
    }
    cmd.arg(archive).arg("-C").arg(&stage);
    let status = cmd
        .status()
        .map_err(|error| Fail(format!("could not run tar: {error}")))?;
    if !status.success() {
        return Err(Fail(format!("tar exited {status}")));
    }
    let mut entries = Vec::new();
    for entry in fs::read_dir(&stage)
        .map_err(|error| Fail(format!("could not read the archive: {error}")))?
    {
        let entry = entry.map_err(|error| Fail(format!("could not read the archive: {error}")))?;
        entries.push(entry.path());
    }
    if entries.len() == 1 && entries[0].is_dir() {
        fs::rename(&entries[0], dest)
            .map_err(|error| Fail(format!("could not move sources: {error}")))?;
        let _ = fs::remove_dir_all(&stage);
    } else {
        fs::rename(&stage, dest)
            .map_err(|error| Fail(format!("could not move sources: {error}")))?;
    }
    if !dest.join("CMakeLists.txt").is_file() {
        return Err(Fail(
            "the archive did not contain the SLua sources (CMakeLists.txt was missing)".to_string(),
        ));
    }
    Ok(())
}

fn is_gzip(path: &Path) -> Result<bool, Fail> {
    let file = fs::File::open(path)
        .map_err(|error| Fail(format!("could not read the archive: {error}")))?;
    let mut magic = [0u8; 2];
    use std::io::Read;
    let mut file = file;
    match file.read(&mut magic) {
        Ok(2) => Ok(magic == [0x1f, 0x8b]),
        Ok(_) => Ok(false),
        Err(error) => Err(Fail(format!("could not read the archive: {error}"))),
    }
}

fn fingerprint(src: &Path) -> Result<String, Fail> {
    let listed = compiled_files(src)?;
    let mut hasher = Sha256::new();
    for relative in &listed {
        let path = src.join(relative);
        let bytes = fs::read(&path).map_err(|error| {
            Fail(format!(
                "could not read compiled source {}: {error}",
                relative
            ))
        })?;
        hasher.update(relative.as_bytes());
        hasher.update([0]);
        hasher.update(bytes);
    }
    Ok(hex(&hasher.finalize()))
}

fn patch_fingerprint(manifest: &Path) -> Result<String, Fail> {
    let mut hasher = Sha256::new();
    for name in PATCH_FILES {
        let relative = format!("slua-patch/{name}");
        let bytes = fs::read(manifest.join(&relative))
            .map_err(|error| Fail(format!("could not read {relative}: {error}")))?;
        hasher.update(relative.as_bytes());
        hasher.update([0]);
        hasher.update(bytes);
    }
    Ok(hex(&hasher.finalize()))
}

/// The patched copy the engine is built from. A marker records the pin, the
/// sources fingerprint and the patch fingerprint it was made with; any other
/// value rebuilds the copy from the pristine tree.
fn prepare_patched(
    src: &Path,
    patched: &Path,
    manifest: &Path,
    fingerprint: &str,
) -> Result<(), Fail> {
    let marker = format!("{PIN}\n{fingerprint}\n{PATCH_FINGERPRINT}\n");
    let marker_path = patched.join(".ferroan-patched");
    if fs::read_to_string(&marker_path).ok().as_deref() == Some(marker.as_str()) {
        return Ok(());
    }
    if patched.exists() {
        fs::remove_dir_all(patched)
            .map_err(|error| Fail(format!("could not remove the old patched copy: {error}")))?;
    }
    copy_tree(src, patched)?;
    for name in PATCH_DIFFS {
        let relative = format!("slua-patch/{name}");
        let diff = fs::read_to_string(manifest.join(&relative))
            .map_err(|error| Fail(format!("could not read {relative}: {error}")))?;
        apply_patch(patched, &diff)?;
    }
    let declarations = fs::read_to_string(manifest.join("slua-patch/ossl-builtins.txt"))
        .map_err(|error| Fail(format!("could not read ossl-builtins.txt: {error}")))?;
    // Q481: the Phlox-only `ll*` names a row binds, appended the same way.
    let ll_declarations = fs::read_to_string(manifest.join("slua-patch/ll-builtins.txt"))
        .map_err(|error| Fail(format!("could not read ll-builtins.txt: {error}")))?;
    let builtins_path = patched.join("builtins.txt");
    let mut builtins = fs::read_to_string(&builtins_path)
        .map_err(|error| Fail(format!("could not read builtins.txt: {error}")))?;
    if !builtins.ends_with('\n') {
        builtins.push('\n');
    }
    builtins.push_str(&declarations);
    if !builtins.ends_with('\n') {
        builtins.push('\n');
    }
    builtins.push_str(&ll_declarations);
    fs::write(&builtins_path, builtins)
        .map_err(|error| Fail(format!("could not write builtins.txt: {error}")))?;
    fs::write(&marker_path, marker)
        .map_err(|error| Fail(format!("could not write the patch marker: {error}")))
}

fn copy_tree(from: &Path, to: &Path) -> Result<(), Fail> {
    fs::create_dir_all(to)
        .map_err(|error| Fail(format!("could not create {}: {error}", to.display())))?;
    for entry in fs::read_dir(from)
        .map_err(|error| Fail(format!("could not read {}: {error}", from.display())))?
    {
        let entry =
            entry.map_err(|error| Fail(format!("could not read a source file: {error}")))?;
        let kind = entry
            .file_type()
            .map_err(|error| Fail(format!("could not read a source file: {error}")))?;
        let target = to.join(entry.file_name());
        if kind.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else if kind.is_file() {
            fs::copy(entry.path(), &target).map_err(|error| {
                Fail(format!(
                    "could not copy {}: {error}",
                    entry.path().display()
                ))
            })?;
        }
    }
    Ok(())
}

/// Applies a unified diff with no fuzz: each hunk's context and removed
/// lines must sit exactly at the hunk's old line number, shifted only by the
/// lines earlier hunks of the same file added or removed.
fn apply_patch(root: &Path, diff: &str) -> Result<(), Fail> {
    let mut lines = diff.lines().peekable();
    let mut files = 0usize;
    while let Some(line) = lines.next() {
        let Some(old_path) = line.strip_prefix("--- a/") else {
            continue;
        };
        let Some(new_line) = lines.next() else {
            return Err(Fail("the patch ends after a --- line".to_owned()));
        };
        if new_line.strip_prefix("+++ b/") != Some(old_path) {
            return Err(Fail(format!("the patch renames or garbles {old_path}")));
        }
        let path = root.join(old_path);
        let text = fs::read_to_string(&path)
            .map_err(|error| Fail(format!("could not read {old_path} to patch it: {error}")))?;
        let had_newline = text.ends_with('\n');
        let mut body: Vec<String> = text.lines().map(str::to_owned).collect();
        let mut shift: isize = 0;
        while let Some(header) = lines.peek().copied() {
            if !header.starts_with("@@ ") {
                break;
            }
            lines.next();
            let (start, old_count, new_count) = hunk_counts(header)?;
            let mut old = Vec::new();
            let mut new = Vec::new();
            while old.len() < old_count || new.len() < new_count {
                let Some(row) = lines.next() else {
                    return Err(Fail(format!(
                        "{old_path}: the hunk at line {start} is cut short"
                    )));
                };
                if let Some(rest) = row.strip_prefix(' ') {
                    old.push(rest.to_owned());
                    new.push(rest.to_owned());
                } else if let Some(rest) = row.strip_prefix('-') {
                    old.push(rest.to_owned());
                } else if let Some(rest) = row.strip_prefix('+') {
                    new.push(rest.to_owned());
                } else if row.is_empty() {
                    old.push(String::new());
                    new.push(String::new());
                } else {
                    return Err(Fail(format!("{old_path}: bad hunk line {row}")));
                }
            }
            if old.len() != old_count || new.len() != new_count {
                return Err(Fail(format!(
                    "{old_path}: the hunk at line {start} miscounts"
                )));
            }
            if lines.peek().is_some_and(|row| row.starts_with('\\')) {
                // "\ No newline at end of file": the patch never changes a
                // final newline.
                return Err(Fail(format!(
                    "{old_path}: the patch changes a final newline"
                )));
            }
            // A hunk that only inserts (old count 0) is numbered from the
            // line before the insertion; every other hunk from its first line.
            let first = if old_count == 0 {
                start as isize
            } else {
                start as isize - 1
            };
            let at = (first + shift).max(0) as usize;
            if body.get(at..at + old.len()) != Some(&old[..]) {
                return Err(Fail(format!(
                    "{old_path}: the hunk at line {start} does not match the pinned file"
                )));
            }
            body.splice(at..at + old.len(), new.iter().cloned());
            shift += new.len() as isize - old.len() as isize;
        }
        let mut joined = body.join("\n");
        if had_newline {
            joined.push('\n');
        }
        fs::write(&path, joined)
            .map_err(|error| Fail(format!("could not write {old_path}: {error}")))?;
        files += 1;
    }
    if files == 0 {
        return Err(Fail("the patch names no file".to_owned()));
    }
    Ok(())
}

/// `@@ -start,count +start,count @@`: the old start and both line counts.
/// A count left out is 1, as `diff` writes it.
fn hunk_counts(header: &str) -> Result<(usize, usize, usize), Fail> {
    let bad = || Fail(format!("bad hunk header: {header}"));
    let rest = header.strip_prefix("@@ -").ok_or_else(bad)?;
    let (ranges, _) = rest.split_once(" @@").ok_or_else(bad)?;
    let (old, new) = ranges.split_once(" +").ok_or_else(bad)?;
    let range = |text: &str| -> Result<(usize, usize), Fail> {
        let (start, count) = text.split_once(',').unwrap_or((text, "1"));
        Ok((
            start.parse().map_err(|_| bad())?,
            count.parse().map_err(|_| bad())?,
        ))
    };
    let (start, old_count) = range(old)?;
    let (_, new_count) = range(new)?;
    Ok((start, old_count, new_count))
}

/// The forms table the shim's unported `ossl` and `iw` entries read. One row
/// per declaration line: the table, the name, the return type and the
/// parameter types, as the engine's `LSLIType` numbers.
fn write_ossl_forms(manifest: &Path, out: &Path) -> Result<(), Fail> {
    let text = fs::read_to_string(manifest.join("slua-patch/ossl-builtins.txt"))
        .map_err(|error| Fail(format!("could not read ossl-builtins.txt: {error}")))?;
    let mut rows =
        String::from("// Generated by build.rs from slua-patch/ossl-builtins.txt (D167).\n");
    for line in text.lines() {
        if line.starts_with("//") || line.trim().is_empty() {
            continue;
        }
        let bad = || Fail(format!("ossl-builtins.txt: bad line {line}"));
        let (head, rest) = line.split_once('(').ok_or_else(bad)?;
        let mut head = head.split_whitespace();
        let ret = lsl_itype(head.next().ok_or_else(bad)?).ok_or_else(bad)?;
        let name = head.next().ok_or_else(bad)?;
        let table = if name.starts_with("os") {
            "ossl"
        } else if name.starts_with("iw") {
            "iw"
        } else if name.starts_with("bot") {
            "bot"
        } else {
            return Err(bad());
        };
        if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err(bad());
        }
        let inner = rest.strip_suffix(')').ok_or_else(bad)?;
        let mut params = Vec::new();
        for param in inner.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            let ty = param.split_whitespace().next().ok_or_else(bad)?;
            params.push(lsl_itype(ty).filter(|&code| code != 0).ok_or_else(bad)?);
        }
        if params.len() > OSSL_MAX_PARAMS {
            return Err(Fail(format!(
                "{name} declares {} parameters; the shim holds {OSSL_MAX_PARAMS}",
                params.len()
            )));
        }
        let list: Vec<String> = params.iter().map(u8::to_string).collect();
        rows.push_str(&format!(
            "{{\"{table}\", \"{name}\", {ret}, {}, {{{}}}}},\n",
            params.len(),
            list.join(", ")
        ));
    }
    fs::write(out.join("ferroan_ossl_forms.inc"), rows)
        .map_err(|error| Fail(format!("could not write ferroan_ossl_forms.inc: {error}")))
}

/// The engine's `LSLIType` number for a `builtins.txt` type word.
fn lsl_itype(word: &str) -> Option<u8> {
    Some(match word {
        "void" => 0,
        "integer" => 1,
        "float" => 2,
        "string" => 3,
        "key" => 4,
        "vector" => 5,
        "rotation" => 6,
        "list" => 7,
        _ => return None,
    })
}

fn compiled_files(src: &Path) -> Result<Vec<String>, Fail> {
    let cmake = fs::read_to_string(src.join("Sources.cmake"))
        .map_err(|error| Fail(format!("could not read Sources.cmake: {error}")))?;
    let mut files = Vec::new();
    for target in TARGETS {
        files.extend(target_sources(
            &cmake,
            &format!("target_sources({target} PRIVATE"),
        )?);
    }
    let tailslide = fs::read_to_string(src.join("Tailslide/CMakeLists.txt")).map_err(|error| {
        Fail(format!(
            "could not read Tailslide's CMakeLists.txt: {error}"
        ))
    })?;
    for relative in block_paths(&tailslide, "add_library(libtailslide STATIC")? {
        files.push(format!("Tailslide/{relative}"));
    }
    for relative in block_paths(&tailslide, "target_sources(libtailslide PRIVATE")? {
        if !relative.starts_with('$') {
            files.push(format!("Tailslide/{relative}"));
        }
    }
    files.push("Tailslide/tailslide/lslmini.flex.cc".to_string());
    files.push("Tailslide/tailslide/lslmini.tab.cc".to_string());
    files.push("Tailslide/tailslide/lslmini.tab.hh".to_string());
    files.push("builtins.txt".to_string());
    files.push("LSLBuiltins/src/builtins_embedded.h.in".to_string());
    files.sort();
    files.dedup();
    Ok(files)
}

fn target_sources(text: &str, marker: &str) -> Result<Vec<String>, Fail> {
    block_paths(text, marker)
}

fn block_paths(text: &str, marker: &str) -> Result<Vec<String>, Fail> {
    let Some(start) = text.find(marker) else {
        return Err(Fail(format!("could not find {marker}")));
    };
    let body = &text[start + marker.len()..];
    let Some(end) = body.find('\n') else {
        return Err(Fail(format!("{marker} has no body")));
    };
    // The opening line may be `marker` or `marker\n`. Paths run until a line
    // whose only character is `)`.
    let mut rest = body;
    if !marker.ends_with('\n') {
        rest = body.get(end..).unwrap_or("");
    }
    let mut paths = Vec::new();
    for line in rest.lines() {
        let code = line.split('#').next().unwrap_or("").trim();
        if code == ")" {
            return Ok(paths);
        }
        if !code.is_empty() {
            paths.push(code.to_string());
        }
    }
    Err(Fail(format!("{marker} did not end")))
}

fn compile_engine(src: &Path, build: &Path, layout: &Layout) -> Result<(), Fail> {
    if build.exists() {
        fs::remove_dir_all(build)
            .map_err(|error| Fail(format!("could not remove the old build: {error}")))?;
    }
    let jobs = std::thread::available_parallelism()
        .map(|n| n.get().to_string())
        .unwrap_or_else(|_| "1".to_string());
    let mut configure = Command::new("cmake");
    if let HostKind::WindowsMsvc { static_crt } = layout.kind {
        // The pinned VM returns a C++ container from lua_collectfreeobjects.
        // MSVC requires C++ linkage for it. Keep the VM's longjmp error mode.
        configure.args([
            "-DCMAKE_C_COMPILER=cl",
            "-DCMAKE_CXX_COMPILER=cl",
            "-DLUAU_EXTERN_C=OFF",
            "-DCMAKE_CXX_FLAGS_INIT=/DLUA_USE_LONGJMP=1",
        ]);
        if static_crt {
            configure.arg("-DLUAU_STATIC_CRT=ON");
        }
    } else {
        configure.arg("-DLUAU_EXTERN_C=ON");
    }
    if let Some(generator) = generator(&layout.kind) {
        configure.arg("-G").arg(generator);
    }
    run(configure
        .arg("-S")
        .arg(src)
        .arg("-B")
        .arg(build)
        .arg("-DCMAKE_BUILD_TYPE=Release")
        .arg("-DCMAKE_POSITION_INDEPENDENT_CODE=ON")
        .arg("-DLUAU_BUILD_CLI=OFF")
        .arg("-DLUAU_BUILD_TESTS=OFF")
        .arg("-DLUAU_BUILD_WEB=OFF")
        .arg("-DLUAU_WERROR=OFF")
        .arg("-DTAILSLIDE_SKIP_GEN=ON")
        .arg("-DTAILSLIDE_BUILD_CLI=OFF"))?;
    run(Command::new("cmake")
        .arg("--build")
        .arg(build)
        .arg("--target")
        .arg("Luau.Executor")
        .arg("--target")
        .arg("Luau.Compiler")
        .arg("--parallel")
        .arg(&jobs))?;
    Ok(())
}

/// The CMake generator for the engine build, or `None` for CMake's default.
///
/// Windows keeps Ninja: CMake's default there is Visual Studio, and MSVC
/// builds with `cl` from the developer shell. On Linux and macOS Ninja is
/// used when it is installed. A host without it, such as a self-hosted runner
/// that only has make, gets CMake's default generator, as does any host that
/// sets `CMAKE_GENERATOR`. Both write the static libraries at the top of the
/// build directory.
fn generator(kind: &HostKind) -> Option<&'static str> {
    if matches!(kind, HostKind::WindowsMsvc { .. } | HostKind::WindowsGnu) {
        return Some("Ninja");
    }
    if env::var_os("CMAKE_GENERATOR").is_some() {
        return None;
    }
    let ninja = Command::new("ninja")
        .arg("--version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    match ninja {
        Ok(status) if status.success() => Some("Ninja"),
        _ => None,
    }
}

const UNIX_ENGINES: &[&str] = &[
    "libLuau.Executor.a",
    "libLuau.Compiler.a",
    "libLuau.VM.a",
    "libLuau.Bytecode.a",
    "libLuau.Ast.a",
    "libLuau.LSLBuiltins.a",
    "libLuau.Common.a",
];

const MSVC_ENGINES: &[&str] = &[
    "Luau.Executor.lib",
    "Luau.Compiler.lib",
    "Luau.VM.lib",
    "Luau.Bytecode.lib",
    "Luau.Ast.lib",
    "Luau.LSLBuiltins.lib",
    "Luau.Common.lib",
];

const INCLUDES: &[&str] = &[
    "VM/include",
    "Common/include",
    "Bytecode/include",
    "Executor/include",
    "Compiler/include",
    "Ast/include",
    "LSLBuiltins/include",
];

struct Layout {
    kind: HostKind,
    shim: &'static str,
    combined: &'static str,
    vm: &'static str,
    executor: &'static str,
    engines: &'static [&'static str],
    suffix: &'static str,
    system: &'static [&'static str],
}

enum HostKind {
    Linux,
    Macos,
    WindowsMsvc { static_crt: bool },
    WindowsGnu,
}

fn host_layout(os: &str, target_env: &str) -> Result<Layout, Fail> {
    match (os, target_env) {
        ("linux", _) => Ok(Layout {
            kind: HostKind::Linux,
            shim: "libferroan_executor.a",
            combined: "libferroan_slua.a",
            vm: "libLuau.VM.a",
            executor: "libLuau.Executor.a",
            engines: UNIX_ENGINES,
            suffix: "tailslide.a",
            system: &["pthread", "rt", "dl", "m", "stdc++"],
        }),
        ("macos", _) => Ok(Layout {
            kind: HostKind::Macos,
            shim: "libferroan_executor.a",
            combined: "libferroan_slua.a",
            vm: "libLuau.VM.a",
            executor: "libLuau.Executor.a",
            engines: UNIX_ENGINES,
            suffix: "tailslide.a",
            system: &["pthread", "dl", "m", "c++"],
        }),
        ("windows", "msvc") => Ok(Layout {
            kind: HostKind::WindowsMsvc {
                static_crt: env::var("CARGO_CFG_TARGET_FEATURE")
                    .unwrap_or_default()
                    .split(',')
                    .any(|feature| feature == "crt-static"),
            },
            shim: "ferroan_executor.lib",
            combined: "ferroan_slua.lib",
            vm: "Luau.VM.lib",
            executor: "Luau.Executor.lib",
            engines: MSVC_ENGINES,
            suffix: "tailslide.lib",
            // BCryptGenRandom, the key's OS CSPRNG (Q340), lives in bcrypt.
            system: &["bcrypt"],
        }),
        ("windows", _) => Ok(Layout {
            kind: HostKind::WindowsGnu,
            shim: "libferroan_executor.a",
            combined: "libferroan_slua.a",
            vm: "libLuau.VM.a",
            executor: "libLuau.Executor.a",
            engines: UNIX_ENGINES,
            suffix: "tailslide.a",
            // bcrypt carries BCryptGenRandom here too (mingw-w64 ships it).
            system: &["pthread", "dl", "m", "stdc++", "bcrypt"],
        }),
        (other, env_name) => Err(Fail(format!(
            "no script-engine link layout for {other}-{env_name}"
        ))),
    }
}

/// Compiles the shim. `conformance` is the crate's `conformance` feature: it
/// defines `FERROAN_CONFORMANCE`, which carries the test-only conformance
/// section of `src/executor.cpp` and its header declaration. The default
/// build leaves both out.
fn compile_shim(
    layout: &Layout,
    manifest: &Path,
    src: &Path,
    out: &Path,
    conformance: bool,
) -> Result<(), Fail> {
    match layout.kind {
        HostKind::Linux | HostKind::WindowsGnu => {
            compile_unix(manifest, src, out, "g++", layout.shim, conformance)
        }
        HostKind::Macos => compile_unix(manifest, src, out, "c++", layout.shim, conformance),
        HostKind::WindowsMsvc { static_crt } => {
            compile_msvc(manifest, src, out, layout.shim, static_crt, conformance)
        }
    }
}

fn compile_unix(
    manifest: &Path,
    src: &Path,
    out: &Path,
    compiler: &str,
    shim: &str,
    conformance: bool,
) -> Result<(), Fail> {
    let object = out.join("executor.o");
    let archive = out.join(shim);
    let mut cmd = Command::new(compiler);
    // The pure-function bodies in the shim (F1.3, Q337) reproduce the pin's
    // float and double rounding step by step. Clang contracts `a * b + c`
    // into an FMA by default and GCC does so across statements, on any
    // target that has one (arm64), so contraction is off for the shim.
    // MSVC does not contract without `/fp:contract`.
    cmd.arg("-std=c++17")
        .arg("-O2")
        .arg("-ffp-contract=off")
        .arg("-fPIC")
        .arg("-DNDEBUG");
    if conformance {
        cmd.arg("-DFERROAN_CONFORMANCE=1");
    }
    cmd.arg("-c")
        .arg(manifest.join("src/executor.cpp"))
        .arg("-o")
        .arg(&object);
    for include in INCLUDES {
        cmd.arg("-I").arg(src.join(include));
    }
    cmd.arg("-I").arg(manifest.join("src"));
    // The generated ferroan_bindings.inc lives under OUT_DIR (Q432b).
    cmd.arg("-I").arg(out);
    run(&mut cmd)?;
    replace(&archive)?;
    run(Command::new("ar").arg("crs").arg(&archive).arg(&object))
}

fn compile_msvc(
    manifest: &Path,
    src: &Path,
    out: &Path,
    shim: &str,
    static_crt: bool,
    conformance: bool,
) -> Result<(), Fail> {
    let object = out.join("executor.obj");
    let archive = out.join(shim);
    let mut cmd = Command::new("cl");
    cmd.arg("/nologo")
        .arg("/std:c++17")
        .arg("/O2")
        .arg(if static_crt { "/MT" } else { "/MD" })
        .arg("/DNDEBUG")
        .arg("/DFERROAN_SLUA_CPP_LINKAGE")
        .arg("/EHsc");
    if conformance {
        cmd.arg("/DFERROAN_CONFORMANCE=1");
    }
    cmd.arg("/c")
        .arg(format!("/Fo{}", object.display()))
        .arg(manifest.join("src/executor.cpp"));
    for include in INCLUDES {
        cmd.arg(format!("/I{}", src.join(include).display()));
    }
    cmd.arg(format!("/I{}", manifest.join("src").display()));
    // The generated ferroan_bindings.inc lives under OUT_DIR (Q432b).
    cmd.arg(format!("/I{}", out.display()));
    run(&mut cmd)?;
    replace(&archive)?;
    run(Command::new("lib")
        .arg("/nologo")
        .arg(format!("/OUT:{}", archive.display()))
        .arg(&object))
}

fn link_static(layout: &Layout, build: &Path, out: &Path) -> Result<(), Fail> {
    let mut libs = Vec::new();
    libs.push(out.join(layout.shim));
    for name in layout.engines {
        libs.push(find_named(build, name)?);
    }
    libs.push(find_suffix(build, layout.suffix)?);
    let combined = out.join(layout.combined);
    combine_archives(layout, out, &combined, &libs)?;
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=ferroan_slua");
    for name in layout.system {
        println!("cargo:rustc-link-lib={name}");
    }
    Ok(())
}

fn combine_archives(
    layout: &Layout,
    out: &Path,
    combined: &Path,
    libs: &[PathBuf],
) -> Result<(), Fail> {
    replace(combined)?;
    match layout.kind {
        HostKind::Linux | HostKind::WindowsGnu => combine_mri(out, combined, libs).map_err(Fail),
        HostKind::Macos => {
            let mut cmd = Command::new("libtool");
            cmd.arg("-static").arg("-o").arg(combined);
            for lib in libs {
                cmd.arg(lib);
            }
            run(&mut cmd)
        }
        HostKind::WindowsMsvc { .. } => {
            let mut cmd = Command::new("lib");
            cmd.arg("/nologo")
                .arg(format!("/OUT:{}", combined.display()));
            for lib in libs {
                cmd.arg(lib);
            }
            run(&mut cmd)
        }
    }
}

fn replace(path: &Path) -> Result<(), Fail> {
    if path.exists() {
        fs::remove_file(path)
            .map_err(|error| Fail(format!("could not replace {}: {error}", path.display())))?;
    }
    Ok(())
}

fn lib_present(build: &Path, name: &str) -> bool {
    find_named(build, name).is_ok()
}

fn find_named(dir: &Path, name: &str) -> Result<PathBuf, Fail> {
    let mut found = Vec::new();
    walk(dir, &mut found, &|path| {
        path.file_name().and_then(|file| file.to_str()) == Some(name)
    })?;
    one(name, found)
}

fn find_suffix(dir: &Path, suffix: &str) -> Result<PathBuf, Fail> {
    let mut found = Vec::new();
    walk(dir, &mut found, &|path| {
        path.file_name()
            .and_then(|file| file.to_str())
            .is_some_and(|file| file.ends_with(suffix))
    })?;
    one(suffix, found)
}

fn one(label: &str, found: Vec<PathBuf>) -> Result<PathBuf, Fail> {
    if found.len() == 1 {
        Ok(found
            .into_iter()
            .next()
            .unwrap_or_else(|| PathBuf::from(label)))
    } else {
        Err(Fail(format!(
            "expected one {label} under the SLua build, found {}",
            found.len()
        )))
    }
}

fn walk(dir: &Path, found: &mut Vec<PathBuf>, pred: &dyn Fn(&Path) -> bool) -> Result<(), Fail> {
    if !dir.exists() {
        return Ok(());
    }
    for entry in fs::read_dir(dir)
        .map_err(|error| Fail(format!("could not read {}: {error}", dir.display())))?
    {
        let entry = entry.map_err(|error| Fail(format!("could not read a build file: {error}")))?;
        let path = entry.path();
        if path.is_dir() {
            walk(&path, found, pred)?;
        } else if pred(&path) {
            found.push(path);
        }
    }
    Ok(())
}

fn run(cmd: &mut Command) -> Result<(), Fail> {
    let status = cmd
        .status()
        .map_err(|error| Fail(format!("could not run {}: {error}", program(cmd))))?;
    if status.success() {
        Ok(())
    } else {
        Err(Fail(format!("{} exited {status}", program(cmd))))
    }
}

fn program(cmd: &Command) -> String {
    cmd.get_program().to_string_lossy().into_owned()
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(DIGITS[(byte >> 4) as usize] as char);
        out.push(DIGITS[(byte & 0x0f) as usize] as char);
    }
    out
}

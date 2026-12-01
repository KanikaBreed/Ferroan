// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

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

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use sha2::{Digest, Sha256};

/// `docs/REFERENCES.md` pins `secondlife/slua` here.
const PIN: &str = "a02d459aa0cb64a4c2b3dd4d841e67ba4a01d9b1";

/// SHA-256 of the compiled sources at `PIN`. Moving the pin changes this.
const SOURCES_FINGERPRINT: &str =
    "bc0f0eb932ea37ae6c5f37ef6b488fbcf6c5a1264386d6bdbc4533f2dd727f22";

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
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/executor.cpp");
    println!("cargo:rerun-if-changed=src/ferroan_executor.h");

    let out = env_path("OUT_DIR")?;
    let manifest = env_path("CARGO_MANIFEST_DIR")?;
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

    let stamp_path = out.join("slua-stamp");
    let stamp = format!("{PIN}\n{fingerprint}\n{source_tag}\n");
    let libs_ready = fs::read_to_string(&stamp_path).ok().as_deref() == Some(stamp.as_str())
        && lib_present(&build, "libLuau.VM.a")
        && lib_present(&build, "libLuau.Executor.a");
    if !libs_ready {
        compile_engine(&src, &build)?;
        fs::write(&stamp_path, &stamp)
            .map_err(|error| Fail(format!("could not write stamp: {error}")))?;
    }
    compile_shim(&manifest, &src, &out)?;
    link_static(&build, &out)?;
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

fn compile_engine(src: &Path, build: &Path) -> Result<(), Fail> {
    if build.exists() {
        fs::remove_dir_all(build)
            .map_err(|error| Fail(format!("could not remove the old build: {error}")))?;
    }
    let jobs = std::thread::available_parallelism()
        .map(|n| n.get().to_string())
        .unwrap_or_else(|_| "1".to_string());
    run(Command::new("cmake")
        .arg("-S")
        .arg(src)
        .arg("-B")
        .arg(build)
        .arg("-G")
        .arg("Ninja")
        .arg("-DCMAKE_BUILD_TYPE=Release")
        .arg("-DCMAKE_POSITION_INDEPENDENT_CODE=ON")
        .arg("-DLUAU_BUILD_CLI=OFF")
        .arg("-DLUAU_BUILD_TESTS=OFF")
        .arg("-DLUAU_BUILD_WEB=OFF")
        .arg("-DLUAU_EXTERN_C=ON")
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

fn compile_shim(manifest: &Path, src: &Path, out: &Path) -> Result<(), Fail> {
    let object = out.join("executor.o");
    let archive = out.join("libferroan_executor.a");
    let mut cmd = Command::new("g++");
    cmd.arg("-std=c++17")
        .arg("-O2")
        .arg("-fPIC")
        .arg("-DNDEBUG")
        .arg("-c")
        .arg(manifest.join("src/executor.cpp"))
        .arg("-o")
        .arg(&object);
    for include in [
        "VM/include",
        "Common/include",
        "Bytecode/include",
        "Executor/include",
        "Compiler/include",
        "LSLBuiltins/include",
    ] {
        cmd.arg("-I").arg(src.join(include));
    }
    cmd.arg("-I").arg(manifest.join("src"));
    run(&mut cmd)?;
    if archive.exists() {
        fs::remove_file(&archive)
            .map_err(|error| Fail(format!("could not replace the shim archive: {error}")))?;
    }
    run(Command::new("ar").arg("crs").arg(&archive).arg(&object))?;
    Ok(())
}

fn link_static(build: &Path, out: &Path) -> Result<(), Fail> {
    let mut libs = Vec::new();
    libs.push(out.join("libferroan_executor.a"));
    for name in [
        "libLuau.Executor.a",
        "libLuau.Compiler.a",
        "libLuau.VM.a",
        "libLuau.Bytecode.a",
        "libLuau.Ast.a",
        "libLuau.LSLBuiltins.a",
        "libLuau.Common.a",
    ] {
        libs.push(find_named(build, name)?);
    }
    libs.push(find_suffix(build, "tailslide.a")?);
    println!("cargo:rustc-link-arg=-Wl,--start-group");
    for lib in &libs {
        println!("cargo:rustc-link-arg={}", lib.display());
    }
    println!("cargo:rustc-link-arg=-Wl,--end-group");
    for flag in ["-lpthread", "-lrt", "-ldl", "-lm", "-lstdc++"] {
        println!("cargo:rustc-link-arg={flag}");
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

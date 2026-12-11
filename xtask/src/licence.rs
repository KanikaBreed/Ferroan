// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Keep Ferroan MIT (D162).
//!
//! `headers` refuses a file whose SPDX identifier names a GPL-family or other
//! copyleft licence. `cargo xtask check` and `--docs-only` run it over the
//! tracked files and the untracked files Git does not ignore. A scan that
//! finds no SPDX header at all fails too, because it has not read the tree.
//! The tests plant copyleft headers in a scratch repository, and compare the
//! scan of this repository with a count made without `git grep`.
//!
//! `dependencies` reads `cargo metadata` for the locked workspace. Every
//! workspace crate must be `MIT`. Every other package must declare an SPDX
//! licence with at least one choice that is not copyleft: `MIT OR GPL-3.0`
//! passes, `GPL-3.0` and `MIT AND LGPL-2.1` do not, and a package with only a
//! licence file fails because nothing can clear it. MPL-2.0 and other
//! file-level licences are not refused. `cargo xtask check` runs it; a
//! documentation-only change cannot change the lockfile.

use std::ffi::OsStr;
use std::path::Path;
use std::process::Command;

use serde_json::Value;

/// The header tag, split so this file does not match its own search.
const TAG: &str = concat!("SPDX-", "License-Identifier:");

/// Licence families that require a work built on them to keep their terms.
/// Compared case-insensitively against the start of an SPDX identifier.
/// Creative Commons share-alike licences are matched separately, by
/// `is_share_alike`, because `SA` can follow other elements (`CC-BY-NC-SA`).
const COPYLEFT: [&str; 9] = [
    "GPL", "LGPL", "AGPL", "GFDL", "SSPL", "EUPL", "OSL-", "RPL-", "CPAL-",
];

pub(crate) fn headers(root: &Path) -> bool {
    let scan = match scan_headers(root) {
        Ok(scan) => scan,
        Err(error) => {
            eprintln!("licence headers: {error}");
            return false;
        }
    };
    if scan.seen == 0 {
        // Every Ferroan source file carries a header, so a scan that read
        // none has not read the tree and cannot clear it.
        eprintln!(
            "licence headers: the scan of {} found no SPDX header, so it did not read the tree (D162)",
            root.display()
        );
        return false;
    }
    if scan.problems.is_empty() {
        println!(
            "Licence headers: no copyleft SPDX identifier in {} headers.",
            scan.seen
        );
        return true;
    }
    for problem in &scan.problems {
        eprintln!("licence headers: {problem} (Ferroan is MIT, D162)");
    }
    false
}

/// What one pass over the tree found.
#[derive(Debug)]
struct HeaderScan {
    /// Lines that carry the SPDX tag.
    seen: usize,
    /// `path:line: identifiers` for each header that names a copyleft licence.
    problems: Vec<String>,
}

/// Read every SPDX header in the tracked files and in the untracked files Git
/// does not ignore.
fn scan_headers(root: &Path) -> Result<HeaderScan, String> {
    let output = git(root)
        .args(["grep", "-I", "-n", "--untracked", "-F", TAG, "--", "."])
        .output()
        .map_err(|error| format!("could not run git grep: {error}"))?;
    // git grep exits 1 when nothing matches, which is not an error here.
    if !output.status.success() && output.status.code() != Some(1) {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("git grep failed: {stderr}"));
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let mut seen = 0usize;
    let mut problems = Vec::new();
    for line in text.lines() {
        let Some((place, content)) = split_grep_line(line) else {
            continue;
        };
        let Some(expression) = header_expression(content) else {
            continue;
        };
        seen += 1;
        let hits = copyleft_ids(expression);
        if !hits.is_empty() {
            problems.push(format!("{place}: {}", hits.join(", ")));
        }
    }
    Ok(HeaderScan { seen, problems })
}

/// `git` run in `root`, without a repository the caller's environment names.
fn git(root: &Path) -> Command {
    let mut command = Command::new("git");
    command
        .current_dir(root)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE");
    command
}

pub(crate) fn dependencies(root: &Path, cargo: &OsStr) -> bool {
    let output = match Command::new(cargo)
        .args(["metadata", "--format-version", "1", "--locked"])
        .current_dir(root)
        .output()
    {
        Ok(output) => output,
        Err(error) => {
            eprintln!("dependency licences: could not run cargo metadata: {error}");
            return false;
        }
    };
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        eprintln!("dependency licences: cargo metadata failed: {stderr}");
        return false;
    }
    let metadata: Value = match serde_json::from_slice(&output.stdout) {
        Ok(value) => value,
        Err(error) => {
            eprintln!("dependency licences: cargo metadata is not JSON: {error}");
            return false;
        }
    };
    let problems = metadata_problems(&metadata);
    if problems.is_empty() {
        let count = metadata["packages"].as_array().map_or(0, Vec::len);
        println!("Dependency licences: {count} packages, none copyleft-only.");
        return true;
    }
    for problem in &problems {
        eprintln!("dependency licences: {problem} (Ferroan is MIT, D162)");
    }
    false
}

fn metadata_problems(metadata: &Value) -> Vec<String> {
    let Some(packages) = metadata["packages"].as_array() else {
        return vec!["cargo metadata has no package list".to_string()];
    };
    let members: Vec<&str> = metadata["workspace_members"]
        .as_array()
        .map(|ids| ids.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let mut problems = Vec::new();
    for package in packages {
        let name = package["name"].as_str().unwrap_or("?");
        let version = package["version"].as_str().unwrap_or("?");
        let id = package["id"].as_str().unwrap_or("");
        let license = package["license"].as_str();
        if members.contains(&id) {
            if license != Some("MIT") {
                problems.push(format!(
                    "workspace crate {name} is {}, not MIT",
                    license.unwrap_or("unlicensed")
                ));
            }
            continue;
        }
        match license {
            None => problems.push(format!(
                "{name} {version} declares no SPDX licence, so it cannot be cleared"
            )),
            Some(expression) => match has_permissive_choice(expression) {
                Ok(true) => {}
                Ok(false) => problems.push(format!(
                    "{name} {version} is {expression}, which has no choice that is not copyleft"
                )),
                Err(error) => problems.push(format!(
                    "{name} {version} has licence {expression:?} that does not parse: {error}"
                )),
            },
        }
    }
    problems
}

/// `path:line` and the matched text of one `git grep -n` line.
fn split_grep_line(line: &str) -> Option<(&str, &str)> {
    let (path, rest) = line.split_once(':')?;
    let (number, content) = rest.split_once(':')?;
    let place_len = path.len() + 1 + number.len();
    Some((&line[..place_len], content))
}

/// The SPDX expression after the tag, without a closing comment marker.
fn header_expression(content: &str) -> Option<&str> {
    let at = content.find(TAG)?;
    let mut expression = content[at + TAG.len()..].trim();
    for end in ["*/", "-->", "#}"] {
        if let Some(stripped) = expression.strip_suffix(end) {
            expression = stripped.trim_end();
        }
    }
    Some(expression)
}

fn is_copyleft(id: &str) -> bool {
    let id = id.trim_end_matches('+').to_ascii_uppercase();
    COPYLEFT.iter().any(|family| id.starts_with(family)) || is_share_alike(&id)
}

/// A Creative Commons identifier with a share-alike element: `CC-BY-SA-4.0`,
/// `CC-BY-NC-SA-4.0`, `CC-BY-SA-3.0-AT`. Expects an upper-case identifier.
fn is_share_alike(id: &str) -> bool {
    id.strip_prefix("CC-")
        .is_some_and(|rest| rest.split('-').any(|element| element == "SA"))
}

/// Every licence identifier in an expression that is copyleft. Exception
/// names after `WITH` are not licences and are skipped.
fn copyleft_ids(expression: &str) -> Vec<String> {
    let mut hits = Vec::new();
    let mut after_with = false;
    for token in tokens(expression) {
        match token {
            Token::With => after_with = true,
            Token::Id(id) => {
                if !after_with && is_copyleft(id) {
                    hits.push(id.to_string());
                }
                after_with = false;
            }
            _ => after_with = false,
        }
    }
    hits
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Token<'a> {
    Open,
    Close,
    And,
    Or,
    With,
    Id(&'a str),
}

/// SPDX tokens. The old crates.io `/` separator reads as `OR`.
fn tokens(expression: &str) -> Vec<Token<'_>> {
    let mut out = Vec::new();
    let mut start = None;
    for (at, ch) in expression.char_indices() {
        match ch {
            '(' | ')' | '/' => {
                push_word(expression, start.take(), at, &mut out);
                out.push(match ch {
                    '(' => Token::Open,
                    ')' => Token::Close,
                    _ => Token::Or,
                });
            }
            ch if ch.is_whitespace() => push_word(expression, start.take(), at, &mut out),
            _ => {
                if start.is_none() {
                    start = Some(at);
                }
            }
        }
    }
    push_word(expression, start, expression.len(), &mut out);
    out
}

fn push_word<'a>(expression: &'a str, start: Option<usize>, end: usize, out: &mut Vec<Token<'a>>) {
    if let Some(from) = start {
        out.push(match &expression[from..end] {
            "AND" | "and" => Token::And,
            "OR" | "or" => Token::Or,
            "WITH" | "with" => Token::With,
            id => Token::Id(id),
        });
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    Open,
    And,
    Or,
}

/// Whether some choice the expression allows avoids every copyleft licence.
/// `AND` binds tighter than `OR`. The evaluation keeps its own stacks rather
/// than recursing, so nesting depth costs only memory in proportion to the
/// string cargo already holds.
fn has_permissive_choice(expression: &str) -> Result<bool, String> {
    let mut values: Vec<bool> = Vec::new();
    let mut ops: Vec<Op> = Vec::new();
    let mut expect_operand = true;
    let mut after_with = false;
    for token in tokens(expression) {
        match token {
            Token::Id(id) => {
                if after_with {
                    // An exception name: the licence before WITH decides.
                    after_with = false;
                    continue;
                }
                if !expect_operand {
                    return Err(format!("unexpected identifier {id}"));
                }
                values.push(!is_copyleft(id));
                expect_operand = false;
            }
            Token::With => {
                if expect_operand {
                    return Err("WITH without a licence".to_string());
                }
                after_with = true;
            }
            Token::Open => {
                if !expect_operand {
                    return Err("unexpected (".to_string());
                }
                ops.push(Op::Open);
            }
            Token::Close => {
                if expect_operand || after_with {
                    return Err("unexpected )".to_string());
                }
                loop {
                    match ops.pop() {
                        Some(Op::Open) => break,
                        Some(op) => apply(op, &mut values)?,
                        None => return Err("unbalanced )".to_string()),
                    }
                }
            }
            Token::And | Token::Or => {
                if expect_operand || after_with {
                    return Err("operator without a left operand".to_string());
                }
                let op = if token == Token::And { Op::And } else { Op::Or };
                while let Some(&top) = ops.last() {
                    // AND before OR; equal operators fold left.
                    if top == Op::Open || (top == Op::Or && op == Op::And) {
                        break;
                    }
                    ops.pop();
                    apply(top, &mut values)?;
                }
                ops.push(op);
                expect_operand = true;
            }
        }
    }
    if expect_operand || after_with {
        return Err("incomplete expression".to_string());
    }
    while let Some(op) = ops.pop() {
        if op == Op::Open {
            return Err("unbalanced (".to_string());
        }
        apply(op, &mut values)?;
    }
    match values.as_slice() {
        [value] => Ok(*value),
        _ => Err("malformed expression".to_string()),
    }
}

fn apply(op: Op, values: &mut Vec<bool>) -> Result<(), String> {
    let (Some(right), Some(left)) = (values.pop(), values.pop()) else {
        return Err("operator without operands".to_string());
    };
    values.push(match op {
        Op::And => left && right,
        Op::Or => left || right,
        Op::Open => return Err("unbalanced (".to_string()),
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn dependency_expressions_need_a_choice_that_is_not_copyleft() {
        for passing in [
            "MIT",
            "MIT OR Apache-2.0",
            "Apache-2.0/MIT",
            "MIT OR Apache-2.0 OR LGPL-2.1-or-later",
            "(MIT OR Apache-2.0) AND Unicode-3.0",
            "Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT",
            "MPL-2.0",
            "GPL-3.0 OR MIT",
            "BSD-3-Clause AND (GPL-2.0 OR Zlib)",
            "MIT OR Apache-2.0 AND GPL-3.0",
            "CC-BY-4.0",
            "CC-BY-NC-ND-4.0",
            "CC0-1.0",
            "CC-BY-NC-SA-4.0 OR MIT",
        ] {
            assert_eq!(has_permissive_choice(passing), Ok(true), "{passing}");
        }
        for failing in [
            "GPL-3.0-or-later",
            "GPL-2.0+",
            "AGPL-3.0-only",
            "LGPL-2.1",
            "MIT AND LGPL-2.1-or-later",
            "(MIT OR Apache-2.0) AND GPL-3.0",
            "GPL-2.0 WITH Classpath-exception-2.0",
            "(MIT OR Apache-2.0) AND GPL-3.0 AND MIT",
            "EUPL-1.2",
            "SSPL-1.0",
            "GFDL-1.3-or-later",
            "GFDL-1.2-invariants-only",
            "CC-BY-SA-4.0",
            "CC-BY-NC-SA-4.0",
            "cc-by-nc-sa-2.0",
            "CC-BY-SA-3.0-AT",
            "MIT AND CC-BY-NC-SA-4.0",
        ] {
            assert_eq!(has_permissive_choice(failing), Ok(false), "{failing}");
        }
        for broken in [
            "",
            "MIT OR",
            "(MIT",
            "MIT)",
            "MIT Apache-2.0",
            "WITH x",
            "AND MIT",
        ] {
            assert!(has_permissive_choice(broken).is_err(), "{broken:?}");
        }
    }

    #[test]
    fn headers_name_every_copyleft_identifier() {
        let gpl = format!("// {TAG} GPL-3.0-or-later");
        let found = header_expression(&gpl).map(copyleft_ids);
        assert_eq!(found, Some(vec!["GPL-3.0-or-later".to_string()]));
        let mixed = format!("/* {TAG} MIT OR AGPL-3.0-only */");
        let found = header_expression(&mixed).map(copyleft_ids);
        assert_eq!(found, Some(vec!["AGPL-3.0-only".to_string()]));
        let share_alike = format!("<!-- {TAG} CC-BY-NC-SA-4.0 AND GFDL-1.3-only -->");
        let found = header_expression(&share_alike).map(copyleft_ids);
        assert_eq!(
            found,
            Some(vec![
                "CC-BY-NC-SA-4.0".to_string(),
                "GFDL-1.3-only".to_string()
            ])
        );
        for clean in [
            "MIT",
            "MPL-2.0 AND BSD-3-Clause",
            "BSD-3-Clause",
            "CC-BY-4.0",
            "CC-BY-NC-ND-4.0",
            "CC0-1.0",
        ] {
            let line = format!("// {TAG} {clean}");
            assert_eq!(header_expression(&line).map(copyleft_ids), Some(vec![]));
        }
        let exception = format!("# {TAG} Apache-2.0 WITH GPL-like-exception");
        assert_eq!(
            header_expression(&exception).map(copyleft_ids),
            Some(vec![])
        );
        assert_eq!(header_expression("// no header here"), None);
        assert_eq!(
            split_grep_line("a/b.rs:12:// text: more"),
            Some(("a/b.rs:12", "// text: more"))
        );
    }

    /// A scratch Git repository under the system temporary directory,
    /// removed when dropped.
    struct Fixture(std::path::PathBuf);

    impl Fixture {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("ferroan-licence-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("create fixture directory");
            let status = git(&dir)
                .args(["init", "-q", "."])
                .status()
                .expect("run git init");
            assert!(status.success(), "git init failed");
            Fixture(dir)
        }

        fn write(&self, path: &str, text: &str) {
            let path = self.0.join(path);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).expect("create fixture subdirectory");
            }
            std::fs::write(path, text).expect("write fixture file");
        }

        fn track(&self, paths: &[&str]) {
            let status = git(&self.0)
                .arg("add")
                .arg("--")
                .args(paths)
                .status()
                .expect("run git add");
            assert!(status.success(), "git add failed");
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn scan_reports_planted_copyleft_headers_and_skips_ignored_files() {
        let repo = Fixture::new("planted");
        repo.write("src/clean.rs", &format!("// {TAG} MIT\nfn main() {{}}\n"));
        repo.write(
            "src/tracked_gpl.rs",
            &format!("// Copyright\n// {TAG} GPL-3.0-or-later\n"),
        );
        repo.write(
            "docs/dual.md",
            &format!("<!-- {TAG} MIT OR AGPL-3.0-only -->\n"),
        );
        repo.write("untracked_gpl.rs", &format!("// {TAG} LGPL-2.1\n"));
        repo.write("ignored/gpl.rs", &format!("// {TAG} GPL-2.0\n"));
        repo.write(".gitignore", "ignored/\n");
        repo.write("no_header.rs", "fn main() {}\n");
        repo.track(&[
            "src/clean.rs",
            "src/tracked_gpl.rs",
            "docs/dual.md",
            ".gitignore",
            "no_header.rs",
        ]);

        let scan = scan_headers(&repo.0).expect("scan the fixture");
        assert_eq!(scan.seen, 4, "{scan:?}");
        let mut problems = scan.problems.clone();
        problems.sort();
        assert_eq!(
            problems,
            [
                "docs/dual.md:1: AGPL-3.0-only",
                "src/tracked_gpl.rs:2: GPL-3.0-or-later",
                "untracked_gpl.rs:1: LGPL-2.1",
            ],
            "{scan:?}"
        );
        assert!(!headers(&repo.0));
    }

    #[test]
    fn a_scan_that_reads_no_header_fails() {
        let repo = Fixture::new("empty");
        repo.write("README.md", "No header here.\n");
        repo.track(&["README.md"]);
        let scan = scan_headers(&repo.0).expect("scan the fixture");
        assert_eq!(scan.seen, 0, "{scan:?}");
        assert!(!headers(&repo.0));
    }

    /// The scan of the real tree sees every SPDX line in every file Git
    /// lists, counted here without `git grep`, so a change to the grep
    /// invocation that skips files fails instead of clearing them.
    #[test]
    fn scan_of_the_repository_sees_every_header() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("xtask sits under the workspace root");
        let listed = git(root)
            .args([
                "ls-files",
                "-z",
                "--cached",
                "--others",
                "--exclude-standard",
            ])
            .output()
            .expect("run git ls-files");
        assert!(listed.status.success(), "git ls-files failed");
        let mut expected = 0usize;
        let mut own_header = false;
        for path in listed.stdout.split(|byte| *byte == 0) {
            if path.is_empty() {
                continue;
            }
            let path = String::from_utf8_lossy(path);
            // A tracked file deleted from the worktree is not read.
            let Ok(bytes) = std::fs::read(root.join(path.as_ref())) else {
                continue;
            };
            // git grep -I skips binary files.
            if bytes.contains(&0) {
                continue;
            }
            let text = String::from_utf8_lossy(&bytes);
            let lines = text.lines().filter(|line| line.contains(TAG)).count();
            expected += lines;
            if path == "xtask/src/licence.rs" && lines > 0 {
                own_header = true;
            }
        }
        assert!(own_header, "xtask/src/licence.rs has no SPDX line");
        assert!(expected > 0);
        let scan = scan_headers(root).expect("scan the repository");
        assert_eq!(scan.seen, expected, "{scan:?}");
    }

    #[test]
    fn metadata_refuses_copyleft_only_and_undeclared_packages() {
        let metadata = json!({
            "workspace_members": ["path+file:///w/a#0.1.0", "path+file:///w/b#0.1.0"],
            "packages": [
                {"name": "a", "version": "0.1.0", "id": "path+file:///w/a#0.1.0", "license": "MIT"},
                {"name": "b", "version": "0.1.0", "id": "path+file:///w/b#0.1.0", "license": "GPL-3.0-or-later"},
                {"name": "ok", "version": "1.0.0", "id": "registry+x#ok@1.0.0", "license": "MIT OR Apache-2.0"},
                {"name": "dual", "version": "1.0.0", "id": "registry+x#dual@1.0.0", "license": "GPL-3.0 OR MIT"},
                {"name": "gpl", "version": "2.0.0", "id": "registry+x#gpl@2.0.0", "license": "GPL-3.0"},
                {"name": "file", "version": "3.0.0", "id": "registry+x#file@3.0.0", "license": null}
            ]
        });
        let problems = metadata_problems(&metadata);
        assert_eq!(problems.len(), 3, "{problems:?}");
        assert!(problems[0].contains("workspace crate b"), "{problems:?}");
        assert!(problems[1].starts_with("gpl 2.0.0"), "{problems:?}");
        assert!(problems[2].starts_with("file 3.0.0"), "{problems:?}");
    }
}

// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! `cargo xtask frame-split` — the Q795 measurement and the Q795a fidelity
//! checks, so the record in `docs/found/Q795.md` can be re-run from a clean
//! checkout instead of resting on the scratch scripts that took it.
//!
//! `measure <rev> --since <date>` re-runs the measurement: for every commit
//! in the window that touched one of the two hot files, the pre- and
//! post-image of the file are scanned, every changed line of every hunk is
//! attributed to the **innermost item** that encloses it, and a hunk counts
//! once per item it touches. An item is an `fn`, an `impl` block, a `mod`, a
//! `struct`/`enum`/`trait`/`type` declaration, a `match`, a `const`/`static`
//! or a `macro_rules!`; braces that open nothing (an `if`, a `loop`, a
//! closure body) are tracked for depth but are not items, so a line inside
//! one is still owned by the nearest real item. Comments and literal bodies
//! are neutralised before the brace walk, so a `{` inside a format string
//! moves no boundary, and an item's first line is extended back over its own
//! doc comments and attributes, so a hunk that rewrites a doc comment is a
//! hunk in that item. The scanner is a heuristic, not a compiler front end.
//!
//! `verify-move <commit>` re-proves Q795a's move from the commit itself: the
//! 547-line run is byte-identical between the two files, the post-move
//! `frame.rs` is the pre-move file minus that run plus the declaration and
//! minus the leftover blank, and no other line was rewritten. It is pinned
//! to the one commit that moved the run,
//! `83becf414210cffdb4c595c7585e70114d731774`, and refuses any other: the
//! run's bounds `RUN_START`/`RUN_END` are line numbers in that commit's
//! parent, and no later image — the branch tip after the six merge rounds,
//! where main's additions grew the run to 584 lines and moved it — has them.
//!
//! `verify-sort <commit>` re-proves the sort the same way: every
//! `enum Request` variant and every `match request` arm is hashed — the hash
//! covers the entry's whole text, attributes and doc lines above the name
//! included, so an arm body paired with a same-typed wrong pattern cannot
//! pass — before and after, the two hash multisets must be equal, and both
//! lists must be in name order afterwards. It is pinned to the one commit
//! that wrote the sort, `8c579463738415842f7831e7780cc3694b109c4d`, and
//! refuses any other: `VARIANTS`, `ARMS` and `SORTED_LINES` are that
//! commit's counts, and the merged images hold 150 variants and 149 arms,
//! so a later commit would report failures that mean nothing.
//!
//! `split <area>` performs Q795b's move: it reads the working tree's
//! `crates/ferroan-scene/src/frame.rs`, cuts the top-level items each area
//! names out of it, widens every one that was private to `pub(super)`, the
//! visibility a private item of `crate::frame` had, being the frame module and
//! its descendants, and writes the child modules beside it, so the move is a
//! re-runnable command and not a hand edit. The re-run works only while the
//! branch carrying the move is unmerged, against a main whose `frame.rs`
//! still holds the items: a merge round is then take origin/main's `frame.rs`,
//! re-run `split`, commit. The command refuses a `frame.rs` that already
//! declares one of the areas' modules, because such a file is the split image
//! and holds nothing left to cut, and once the move has landed origin/main's
//! `frame.rs` is exactly that, so a later round does not re-run the command:
//! it resolves a merge in the child module that owns the changed item, or
//! restores the `frame.rs` from before the declarations landed -- the merge
//! base's, still holding every item -- carries main's changes into it and
//! re-runs `split all`. A base written for the old depth carries file-relative
//! paths -- a doc link, an include -- that the move rebases one directory
//! deeper; the run warns naming every moved line that carries a `../`, and the
//! round gives those paths one more `../` level in the child, where the tree
//! already carries the Q608 link's fix. The formatter runs over the written
//! files and only
//! those, and any failure after the pre-run images are captured -- a write or
//! the formatter -- puts every file back exactly as the run found it, so a
//! failed run leaves no half-split tree. `--list` prints every top-level item
//! with its range, which is how a new area's rows are chosen.
//!
//! None of the four is part of `cargo xtask check`; the record names the
//! commands and the window they were taken at.

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::path::Path;
use std::process::{Command, ExitCode};

use sha2::{Digest, Sha256};

/// The two files the measurement covers, in the record's order.
const FILES: [&str; 2] = [
    "crates/ferroan-scene/src/frame.rs",
    "crates/ferroan-region/src/main.rs",
];

/// Q795a's moved run: 1-based inclusive lines of `frame.rs` at the move
/// commit's parent, and the declaration block the move left in their place.
const RUN_START: usize = 3726;
const RUN_END: usize = 4272;
const DECL: [&str; 6] = [
    "",
    "// Q795a: the areas that moved out of this file, one child module per area.",
    "// Each holds its own `impl` block for the type it serves, with its tests",
    "// beside it. The measurement behind the split and the rest of the map are in",
    "// docs/found/Q795.md.",
    "mod scene_open;",
];
/// The head line the declaration goes after, in the pre-move file.
const ANCHOR: &str = "pub use crate::sim_stats::StatsSnapshot;";

const FRAME: &str = "crates/ferroan-scene/src/frame.rs";
const MOVED_FILE: &str = "crates/ferroan-scene/src/frame/scene_open.rs";

/// The one commit each verify command proves, which is the one it refuses
/// any other of: `RUN_START`/`RUN_END` above and `VARIANTS`/`ARMS`/
/// `SORTED_LINES` below are the images of these two commits, and a check run
/// against any other commit — including the branch tip after the two merge
/// rounds — would compare a later image against another commit's numbers and
/// report failures that mean nothing, so `one_commit` refuses it before
/// running.
const MOVE_COMMIT: &str = "83becf414210cffdb4c595c7585e70114d731774";
const SORT_COMMIT: &str = "8c579463738415842f7831e7780cc3694b109c4d";

// --------------------------------------------------------------------------
// the three commands
// --------------------------------------------------------------------------

pub(crate) fn measure(args: &[&str]) -> ExitCode {
    let mut rev: Option<&str> = None;
    let mut since: Option<&str> = None;
    let mut files: Vec<String> = Vec::new();
    let mut json: Option<&str> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i] {
            "--since" => {
                i += 1;
                match args.get(i) {
                    Some(value) => since = Some(value),
                    None => return measure_usage("--since needs a date"),
                }
            }
            "--file" => {
                i += 1;
                match args.get(i) {
                    Some(value) => files.push((*value).to_string()),
                    None => return measure_usage("--file needs a path"),
                }
            }
            "--json" => {
                i += 1;
                match args.get(i) {
                    Some(value) => json = Some(value),
                    None => return measure_usage("--json needs a path"),
                }
            }
            other => {
                if other.starts_with("--") {
                    return measure_usage(&format!("unknown option {other}"));
                }
                if rev.is_none() {
                    rev = Some(other);
                } else {
                    return measure_usage(&format!("unexpected argument {other}"));
                }
            }
        }
        i += 1;
    }
    let Some(rev) = rev else {
        return measure_usage("measure needs the revision to measure at");
    };
    let Some(since) = since else {
        return measure_usage(
            "measure needs --since <date>: the window is pinned so the table is \
             reproducible at any later date",
        );
    };
    if files.is_empty() {
        files = FILES.iter().map(|f| (*f).to_string()).collect();
    }
    let root = repo_root();
    match run_measure(&root, rev, since, &files, json.map(Path::new)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(text) => {
            eprintln!("frame-split measure: {text}");
            ExitCode::FAILURE
        }
    }
}

fn measure_usage(problem: &str) -> ExitCode {
    eprintln!("frame-split measure: {problem}");
    eprintln!(
        "usage: cargo xtask frame-split measure <rev> --since <date> [--file <path>]... [--json <path>]"
    );
    ExitCode::from(2)
}

pub(crate) fn verify_move(args: &[&str]) -> ExitCode {
    one_commit("verify-move", MOVE_COMMIT, args, |sha| {
        run_verify_move(&repo_root(), sha)
    })
}

pub(crate) fn verify_sort(args: &[&str]) -> ExitCode {
    one_commit("verify-sort", SORT_COMMIT, args, |sha| {
        run_verify_sort(&repo_root(), sha)
    })
}

fn one_commit(
    what: &str,
    pinned: &str,
    args: &[&str],
    run: impl FnOnce(&str) -> Result<(), String>,
) -> ExitCode {
    if args.len() != 1 {
        eprintln!(
            "frame-split {what}: needs exactly one commit; got {}",
            args.len()
        );
        eprintln!("usage: cargo xtask frame-split {what} <commit>");
        return ExitCode::from(2);
    }
    // The commit argument is outside input, and the command's constants
    // describe one commit's images: resolve the argument and refuse anything
    // that is not the pinned commit, rather than checking a later image
    // against another commit's numbers and printing failures that mean
    // nothing.
    let given = args[0];
    let resolved = match git(
        &repo_root(),
        &["rev-parse", "--verify", &format!("{given}^{{commit}}")],
    ) {
        Ok(text) => text.trim().to_string(),
        Err(error) => {
            eprintln!("frame-split {what}: {given} does not resolve to a commit: {error}");
            return ExitCode::from(2);
        }
    };
    if let Some(problem) = pin_refusal(pinned, given, &resolved) {
        eprintln!("frame-split {what}: {problem}");
        return ExitCode::from(2);
    }
    match run(&resolved) {
        Ok(()) => ExitCode::SUCCESS,
        Err(text) => {
            eprintln!("frame-split {what}: {text}");
            ExitCode::FAILURE
        }
    }
}

/// The refusal when `given` does not resolve to `pinned`, the one commit the
/// command proves, and `None` when it does. Pure, so the comparison is
/// tested without a repository.
fn pin_refusal(pinned: &str, given: &str, resolved: &str) -> Option<String> {
    if resolved == pinned {
        None
    } else {
        Some(format!(
            "pinned to the one commit {pinned}, whose images its constants \
             describe, and refuses any other; {given} resolves to {resolved}"
        ))
    }
}

/// The workspace root: the parent of this crate's manifest directory.
pub(crate) fn repo_root() -> std::path::PathBuf {
    let manifest = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest
        .parent()
        .map(std::path::Path::to_path_buf)
        .unwrap_or(manifest)
}

fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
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
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn blob(root: &Path, rev: &str, path: &str) -> Result<String, String> {
    let spec = format!("{rev}:{path}");
    git(root, &["show", &spec])
}
// --------------------------------------------------------------------------
// literal and comment neutralising
// --------------------------------------------------------------------------

/// Blank every comment and literal body, keeping offsets and newlines.
///
/// Byte-based: Rust source is UTF-8 and every delimiter this walk reacts to
/// is ASCII, and every range it blanks ends at an ASCII delimiter, so a
/// multi-byte character is never split and the result stays a valid byte map
/// of the input: same length, same newline offsets.
fn neutralise(text: &[u8]) -> Vec<u8> {
    let mut out = text.to_vec();
    let n = text.len();
    let mut i = 0;
    while i < n {
        let ch = text[i];
        if ch == b'/' && i + 1 < n {
            if text[i + 1] == b'/' {
                let j = text[i..]
                    .iter()
                    .position(|&c| c == b'\n')
                    .map_or(n, |k| i + k);
                blank(&mut out, i, j);
                i = j;
                continue;
            }
            if text[i + 1] == b'*' {
                let j = end_block_comment(text, i);
                blank(&mut out, i, j);
                i = j;
                continue;
            }
        }
        if ch == b'"' || ch == b'b' || ch == b'r' {
            if let Some(j) = maybe_string(text, i) {
                blank(&mut out, i, j);
                i = j;
                continue;
            }
            i += 1;
            continue;
        }
        if ch == b'\'' {
            if let Some(j) = char_or_lifetime(text, i) {
                blank(&mut out, i, j);
                i = j;
                continue;
            }
            i += 1;
            continue;
        }
        i += 1;
    }
    out
}

fn blank(out: &mut [u8], i: usize, j: usize) {
    for b in &mut out[i..j] {
        if *b != b'\n' {
            *b = b' ';
        }
    }
}

fn end_block_comment(text: &[u8], i: usize) -> usize {
    let n = text.len();
    let mut depth = 0i64;
    let mut j = i;
    while j < n {
        if j + 1 < n && text[j] == b'/' && text[j + 1] == b'*' {
            depth += 1;
            j += 2;
        } else if j + 1 < n && text[j] == b'*' && text[j + 1] == b'/' {
            depth -= 1;
            j += 2;
            if depth == 0 {
                return j;
            }
        } else {
            j += 1;
        }
    }
    n
}

/// The end offset of the literal starting at `i`, or `None` when `i` is not
/// a literal start. Handles `"..."`, raw `r"..."` and `r#"..."#`, and their
/// `b`/`br` byte forms.
fn maybe_string(text: &[u8], i: usize) -> Option<usize> {
    let n = text.len();
    let mut j = i;
    if text[j] == b'b' {
        j += 1;
        if j >= n || (text[j] != b'"' && text[j] != b'r') {
            return None;
        }
    }
    if text[j] == b'r' {
        j += 1;
        let mut hashes = 0;
        while j < n && text[j] == b'#' {
            hashes += 1;
            j += 1;
        }
        if j >= n || text[j] != b'"' {
            return None;
        }
        j += 1;
        if hashes > 0 {
            let mut k = j;
            loop {
                if k + 1 + hashes > n {
                    return Some(n);
                }
                if text[k] == b'"' && text[k + 1..k + 1 + hashes].iter().all(|&c| c == b'#') {
                    return Some(k + 1 + hashes);
                }
                k += 1;
            }
        }
        return Some(plain_string(text, j));
    }
    if text[j] != b'"' {
        return None;
    }
    Some(plain_string(text, j + 1))
}

fn plain_string(text: &[u8], start: usize) -> usize {
    let n = text.len();
    let mut j = start;
    while j < n {
        let c = text[j];
        if c == b'\\' {
            j += 2;
            continue;
        }
        if c == b'"' {
            return j + 1;
        }
        if c == b'\n' {
            return j;
        }
        j += 1;
    }
    n
}

/// The end offset of a char or byte literal, or `None` for a lifetime, which
/// is left in place.
fn char_or_lifetime(text: &[u8], i: usize) -> Option<usize> {
    let n = text.len();
    let j = i + 1;
    if j >= n {
        return None;
    }
    if text[j] == b'\\' {
        let mut k = j + 1;
        while k < n && text[k] != b'\'' {
            k += 1;
        }
        if k < n && text[k] == b'\'' {
            return Some(k + 1);
        }
        return None;
    }
    if j + 1 < n && text[j + 1] == b'\'' {
        return Some(j + 2);
    }
    None
}

// --------------------------------------------------------------------------
// item classification
// --------------------------------------------------------------------------

fn is_ws(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0x0c | 0x0b)
}

/// The text after zero or more leading `#[...]` / `#![...]` blocks, or
/// `None` when an attribute block has no closing `]`: the measurement's
/// patterns read an attribute as `#!?\[[^\]]*\]`, which cannot cross a `]`,
/// so an unclosed block fails the whole match rather than ending the run.
fn skip_attrs(s: &str) -> Option<&str> {
    let mut rest = s.trim();
    loop {
        let next = if let Some(r) = rest.strip_prefix("#![") {
            r
        } else if let Some(r) = rest.strip_prefix("#[") {
            r
        } else {
            return Some(rest);
        };
        let k = next.find(']')?;
        rest = next[k + 1..].trim();
    }
}

/// The offsets just past each token of a maximal leading run of item
/// qualifiers (`pub`, `pub(...)`, `default`, `unsafe`, `async`, `const`,
/// `extern` with its optional string), in order, starting with 0. The
/// patterns match this run greedily before the keyword and backtrack through
/// it one token at a time, so the keyword is tried at each boundary from the
/// longest run down.
fn qual_positions(s: &str) -> Vec<usize> {
    let b = s.as_bytes();
    let mut positions = vec![0usize];
    let mut pos = 0usize;
    while let Some(end) = one_qual(b, pos) {
        pos = end;
        positions.push(pos);
    }
    positions
}

fn one_qual(b: &[u8], pos: usize) -> Option<usize> {
    // pub(\(...\))? followed by whitespace
    if b.len() >= pos + 3 && &b[pos..pos + 3] == b"pub" {
        let mut k = pos + 3;
        let mut unclosed = false;
        if k < b.len() && b[k] == b'(' {
            match b[k..].iter().position(|&c| c == b')') {
                Some(close) => k += close + 1,
                None => unclosed = true,
            }
        }
        if !unclosed {
            let ws = k;
            while k < b.len() && is_ws(b[k]) {
                k += 1;
            }
            if k > ws {
                return Some(k);
            }
        }
    }
    let words: [&[u8]; 4] = [b"default", b"unsafe", b"async", b"const"];
    for w in words {
        if let Some(end) = word_with_ws(b, pos, w) {
            return Some(end);
        }
    }
    // extern (\s+"[^"]*")? followed by whitespace. The string body is
    // neutralised before classification ever sees it, so the quoted form is
    // kept for faithfulness and matches nothing in practice.
    if b.len() >= pos + 6 && &b[pos..pos + 6] == b"extern" {
        let mut k = pos + 6;
        if k < b.len() && is_ws(b[k]) {
            let mut m = k;
            while m < b.len() && is_ws(b[m]) {
                m += 1;
            }
            if m < b.len()
                && b[m] == b'"'
                && let Some(close) = b[m + 1..].iter().position(|&c| c == b'"')
            {
                k = m + 1 + close + 1;
            }
        }
        let ws = k;
        while k < b.len() && is_ws(b[k]) {
            k += 1;
        }
        if k > ws {
            return Some(k);
        }
    }
    None
}

fn word_with_ws(b: &[u8], pos: usize, w: &[u8]) -> Option<usize> {
    if b.len() < pos + w.len() || &b[pos..pos + w.len()] != w {
        return None;
    }
    let mut k = pos + w.len();
    let ws = k;
    while k < b.len() && is_ws(b[k]) {
        k += 1;
    }
    if k > ws { Some(k) } else { None }
}

/// `<keyword><whitespace><name>`: the name is `[A-Za-z0-9_]+`, the patterns'
/// `\w+` read over the code's characters.
fn kw_name(s: &str, kw: &str) -> Option<String> {
    let rest = s.strip_prefix(kw)?;
    let r = rest.trim_start();
    if r.len() == rest.len() {
        return None;
    }
    let name: String = r
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .collect();
    if name.is_empty() { None } else { Some(name) }
}

/// `impl` and its rest: everything after the keyword, whitespace-collapsed
/// and cut at 80 characters, `impl` itself standing in for an empty rest.
fn impl_label(s: &str) -> Option<String> {
    let rest = s.strip_prefix("impl")?;
    if let Some(c) = rest.chars().next()
        && (c.is_alphanumeric() || c == '_')
    {
        return None;
    }
    let collapsed: String = rest.split_whitespace().collect::<Vec<_>>().join(" ");
    let truncated: String = collapsed.chars().take(80).collect();
    Some(if truncated.is_empty() {
        "impl".to_string()
    } else {
        truncated
    })
}

/// `match` and its scrutinee. The pattern searches for `\bmatch\b` anywhere
/// in the header — `let media = match &request` is a match item whose
/// scrutinee is `&request` — so this takes the leftmost occurrence with a
/// word boundary on both sides, collapses the rest and cuts it at 80
/// characters, `match` itself standing in for an empty scrutinee.
fn match_scrut(s: &str) -> Option<String> {
    const KW: &[u8] = b"match";
    let b = s.as_bytes();
    let mut from = 0usize;
    while let Some(rel) = find_at(b, from, KW) {
        let before_ok = rel == 0 || !is_word_byte(b[rel - 1]);
        let after = rel + KW.len();
        let after_ok = after >= b.len() || !is_word_byte(b[after]);
        if before_ok && after_ok {
            let rest = &s[after..];
            let collapsed: String = rest.split_whitespace().collect::<Vec<_>>().join(" ");
            let truncated: String = collapsed.chars().take(80).collect();
            return Some(if truncated.is_empty() {
                "match".to_string()
            } else {
                truncated
            });
        }
        from = rel + 1;
    }
    None
}

fn is_word_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

/// The offset of `needle` at or after `from`, or `None`.
fn find_at(b: &[u8], from: usize, needle: &[u8]) -> Option<usize> {
    if from + needle.len() > b.len() {
        return None;
    }
    (from..=b.len() - needle.len()).find(|&i| &b[i..i + needle.len()] == needle)
}

/// The name after a `macro_rules!`, which the patterns search for anywhere
/// in the header rather than anchoring at its start.
fn macro_name(s: &str) -> Option<String> {
    const KW: &str = "macro_rules!";
    let mut from = 0;
    while let Some(k) = s[from..].find(KW) {
        let at = from + k;
        let before_ok = at == 0 || {
            let c = s[..at].chars().next_back();
            !c.is_some_and(|c| c.is_alphanumeric() || c == '_')
        };
        if before_ok {
            let rest = &s[at + KW.len()..];
            let r = rest.trim_start();
            let name: String = r
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            if !name.is_empty() {
                return Some(name);
            }
        }
        from = at + 1;
    }
    None
}

/// `const`/`static`, with the optional `mut`.
fn const_name(s: &str) -> Option<String> {
    for kw in ["const", "static"] {
        let Some(rest) = s.strip_prefix(kw) else {
            continue;
        };
        let mut r = rest.trim_start();
        if r.len() == rest.len() {
            continue;
        }
        if let Some(r2) = r.strip_prefix("mut") {
            let r3 = r2.trim_start();
            if r3.len() < r2.len() {
                r = r3;
            }
        }
        let name: String = r
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        if !name.is_empty() {
            return Some(name);
        }
    }
    None
}

/// `(kind, label)` for the text that precedes a `{`, or `None`. The order of
/// the attempts and the backtracking through the qualifier run follow the
/// measurement's patterns: `fn` first, then `impl`, `mod` and the type
/// keywords, each at every qualifier boundary from the longest run down;
/// then the `macro_rules!` search; then the anchored `match`.
fn classify_header(header: &str) -> Option<(&'static str, String)> {
    let after = skip_attrs(header)?;
    let positions = qual_positions(after);
    for take in (0..positions.len()).rev() {
        let rest = &after[positions[take]..];
        if let Some(name) = kw_name(rest, "fn") {
            return Some(("fn", name));
        }
    }
    for take in (0..positions.len()).rev() {
        let rest = &after[positions[take]..];
        if let Some(label) = impl_label(rest) {
            return Some(("impl", label));
        }
    }
    for take in (0..positions.len()).rev() {
        let rest = &after[positions[take]..];
        if let Some(name) = kw_name(rest, "mod") {
            return Some(("mod", name));
        }
    }
    for take in (0..positions.len()).rev() {
        let rest = &after[positions[take]..];
        for kw in ["struct", "enum", "union", "trait"] {
            if let Some(name) = kw_name(rest, kw) {
                return Some(("type", name));
            }
        }
    }
    if let Some(name) = macro_name(header) {
        return Some(("macro", name));
    }
    if let Some(label) = match_scrut(after) {
        return Some(("match", label));
    }
    None
}

/// `(kind, label)` for a statement that ended in `;`: `const`/`static`, then
/// `mod x;`, then the bodyless type declarations.
fn classify_semi(header: &str) -> Option<(&'static str, String)> {
    let after = skip_attrs(header)?;
    let positions = qual_positions(after);
    for take in (0..positions.len()).rev() {
        let rest = &after[positions[take]..];
        if let Some(name) = const_name(rest) {
            return Some(("const", name));
        }
    }
    for take in (0..positions.len()).rev() {
        let rest = &after[positions[take]..];
        if let Some(name) = kw_name(rest, "mod") {
            return Some(("mod", name));
        }
    }
    for take in (0..positions.len()).rev() {
        let rest = &after[positions[take]..];
        for kw in ["struct", "enum", "union", "trait", "type"] {
            if let Some(name) = kw_name(rest, kw) {
                return Some(("type", name));
            }
        }
    }
    None
}

// --------------------------------------------------------------------------
// the scan
// --------------------------------------------------------------------------

/// One item of the file: a brace-delimited declaration or a statement that
/// ended in `;`. `start` is extended back over the item's own doc comments
/// and attributes; `brace_line` is the line the opening `{` sits on (0 for a
/// statement that ended in `;`); `path` holds the ancestor labels, nearest
/// first.
#[derive(Debug)]
pub(crate) struct Item {
    pub(crate) kind: &'static str,
    pub(crate) label: String,
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) brace_line: usize,
    pub(crate) path: Vec<String>,
}

/// The stable identity a hunk is attributed to: an item that only moved
/// still aggregates under the same key.
type Key = (String, String, Vec<String>);

fn no_key() -> Key {
    ("<none>".to_string(), "<none>".to_string(), Vec::new())
}

fn key_of(it: &Item) -> Key {
    (it.kind.to_string(), it.label.clone(), it.path.clone())
}

pub(crate) struct Scan {
    pub(crate) items: Vec<Item>,
    /// 1-based line to the innermost item that spans it. Sized as the
    /// Python scan's: `split('\n')` length plus two.
    owner: Vec<Option<usize>>,
}

/// Walk the neutralised code tracking brace, paren and bracket depth, and
/// return the items plus a per-line owner map. Unbalanced input is an error,
/// as in the scan this port reproduces.
pub(crate) fn scan(text: &str) -> Result<Scan, String> {
    let code_bytes = neutralise(text.as_bytes());
    let code = String::from_utf8(code_bytes)
        .map_err(|_| "neutralised code is not valid UTF-8".to_string())?;
    let orig: Vec<&str> = text.split('\n').collect();
    let nlines = orig.len();
    let cb = code.as_bytes();
    let n = cb.len();

    // The 1-based line of a byte offset: one past the last newline before it.
    let mut newline_ends: Vec<usize> = vec![0];
    for (k, &c) in cb.iter().enumerate() {
        if c == b'\n' {
            newline_ends.push(k + 1);
        }
    }
    let line_of = |pos: usize| newline_ends.partition_point(|&e| e <= pos);

    let mut items: Vec<Item> = Vec::new();
    let mut stack: Vec<Option<usize>> = Vec::new();
    let mut depth: i64 = 0;
    let mut pdepth: i64 = 0;
    let mut kdepth: i64 = 0;
    let mut stmt_start = 0usize;
    let mut i = 0;
    while i < n {
        match cb[i] {
            b'(' => pdepth += 1,
            b')' => pdepth -= 1,
            b'[' => kdepth += 1,
            b']' => kdepth -= 1,
            b'{' => {
                let header = code[stmt_start..i].trim();
                if let Some((kind, label)) = classify_header(header) {
                    let sline = with_docs(&orig, line_of(skip_ws(cb, stmt_start, n)));
                    let path: Vec<String> = stack
                        .iter()
                        .rev()
                        .filter_map(|&x| x)
                        .map(|x| items[x].label.clone())
                        .collect();
                    items.push(Item {
                        kind,
                        label,
                        start: sline,
                        end: 0,
                        brace_line: line_of(i),
                        path,
                    });
                    stack.push(Some(items.len() - 1));
                } else {
                    stack.push(None);
                }
                depth += 1;
                stmt_start = skip_ws(cb, i + 1, n);
            }
            b'}' => {
                depth -= 1;
                if let Some(Some(idx)) = stack.pop() {
                    items[idx].end = line_of(i);
                }
                stmt_start = skip_ws(cb, i + 1, n);
            }
            b';' if pdepth == 0 && kdepth == 0 => {
                let header = code[stmt_start..i].trim();
                if let Some((kind, label)) = classify_semi(header) {
                    let sline = with_docs(&orig, line_of(skip_ws(cb, stmt_start, n)));
                    items.push(Item {
                        kind,
                        label,
                        start: sline,
                        end: line_of(i),
                        brace_line: 0,
                        path: Vec::new(),
                    });
                }
                stmt_start = skip_ws(cb, i + 1, n);
            }
            _ => {}
        }
        i += 1;
    }
    if depth != 0 || pdepth != 0 || kdepth != 0 {
        return Err(format!(
            "unbalanced: braces {depth} parens {pdepth} brackets {kdepth}"
        ));
    }

    // Attribute each line to the innermost item that spans it.
    let mut owner: Vec<Option<usize>> = vec![None; nlines + 2];
    let mut ordered: Vec<usize> = (0..items.len()).collect();
    ordered.sort_by(|&a, &b| {
        items[a]
            .start
            .cmp(&items[b].start)
            .then(items[b].end.cmp(&items[a].end))
    });
    let mut open: Vec<usize> = Vec::new();
    let mut k = 0;
    for (ln, slot) in owner.iter_mut().enumerate().skip(1).take(nlines) {
        while k < ordered.len() && items[ordered[k]].start <= ln {
            open.push(ordered[k]);
            k += 1;
        }
        open.retain(|&x| items[x].end >= ln);
        *slot = open.last().copied();
    }
    Ok(Scan { items, owner })
}

/// Extend an item's first line back over its contiguous leading comments: a
/// doc comment or an attribute block belongs to the item below it, so a hunk
/// that only rewrites the comment is a hunk in that item, not in the
/// enclosing `impl` or `mod`. The walk stops at the first line that is not a
/// comment, which for rustfmt'd code is the blank line or the closing brace
/// above.
fn with_docs(orig: &[&str], start_line: usize) -> usize {
    let mut ln = start_line;
    while ln >= 2 {
        let prev = orig[ln - 2].trim();
        if prev.starts_with("//") || prev.starts_with("/*") || prev.starts_with('*') {
            ln -= 1;
        } else {
            break;
        }
    }
    ln
}

/// First index at or after `pos` that is not one of the walk's whitespace
/// bytes, capped at `limit`.
fn skip_ws(code: &[u8], pos: usize, limit: usize) -> usize {
    let mut pos = pos;
    while pos < limit && matches!(code[pos], b' ' | b'\t' | b'\r' | b'\n') {
        pos += 1;
    }
    pos
}

// --------------------------------------------------------------------------
// the sorted lists: entries, names and hashes
// --------------------------------------------------------------------------

/// One entry of a sorted list: a variant of `enum Request` or an arm of the
/// `match request`, with the attribute and doc lines that sit at the entry
/// indent above its name line.
#[derive(Debug)]
struct Entry {
    name: String,
    start: usize,
    block: Vec<String>,
}

/// Split the body of a list into entries. `first` and `last` are the 1-based
/// lines of the opening and the closing brace, so the body is the file lines
/// `first+1..=last-1`. An entry starts at a line indented exactly `indent`
/// whose first character is uppercase — a variant name, or a match arm's
/// `Request::Name`. The attribute and doc lines that sit at the same indent
/// above it belong to it, and so does everything below it up to the next
/// entry.
fn entries(
    lines: &[String],
    first: usize,
    last: usize,
    indent: usize,
) -> Result<Vec<Entry>, String> {
    let body = &lines[first..last - 1];
    let mut out: Vec<Entry> = Vec::new();
    let mut pending: Vec<String> = Vec::new();
    let mut cur: Option<usize> = None;
    for (offset, text) in body.iter().enumerate() {
        let ln = first + 1 + offset;
        let stripped = text.trim_start_matches(' ');
        let depth = text.len() - stripped.len();
        let at_indent = depth == indent && !stripped.is_empty();
        if at_indent && (stripped.starts_with("#[") || stripped.starts_with("//")) {
            // an attribute or a comment at the entry indent: it belongs to
            // the entry below it, so it waits rather than closing this one
            pending.push(text.clone());
            continue;
        }
        if at_indent && stripped.chars().next().is_some_and(char::is_uppercase) {
            let mut block = std::mem::take(&mut pending);
            block.push(text.clone());
            out.push(Entry {
                name: String::new(),
                start: ln,
                block,
            });
            cur = Some(out.len() - 1);
            continue;
        }
        match cur {
            None => {
                if stripped.is_empty() {
                    pending.push(text.clone());
                    continue;
                }
                return Err(format!("line {ln} is before the first entry: {text:?}"));
            }
            Some(idx) => out[idx].block.push(text.clone()),
        }
    }
    if !pending.is_empty() {
        let head: Vec<&String> = pending.iter().take(3).collect();
        return Err(format!(
            "{} line(s) left with no entry after the last one: {head:?}",
            pending.len()
        ));
    }
    for e in out.iter_mut() {
        let mut name = None;
        for text in &e.block {
            let s = text.trim_start_matches(' ');
            if s.starts_with("#[") || s.starts_with("//") {
                continue;
            }
            match entry_name(s) {
                Some(n) => {
                    name = Some(n);
                    break;
                }
                None => {
                    return Err(format!("entry at line {} has no name: {text:?}", e.start));
                }
            }
        }
        let Some(name) = name else {
            return Err(format!("entry at line {} holds no name line", e.start));
        };
        e.name = name;
    }
    Ok(out)
}

/// The name a list entry starts with: an optional `pub(crate) ` prefix, then
/// an ASCII uppercase word with one optional `::` segment. An or-pattern arm
/// sorts under its first name, which is what this takes.
fn entry_name(s: &str) -> Option<String> {
    let rest = s.strip_prefix("pub(crate) ").unwrap_or(s);
    let mut chars = rest.chars();
    let first = chars.next()?;
    if !first.is_ascii_uppercase() {
        return None;
    }
    let mut name = String::new();
    name.push(first);
    for c in chars {
        if c.is_alphanumeric() || c == '_' {
            name.push(c);
        } else {
            break;
        }
    }
    if rest[name.len()..].starts_with("::") {
        let after = &rest[name.len() + 2..];
        let mut seg = String::new();
        for c in after.chars() {
            if c.is_alphanumeric() || c == '_' {
                seg.push(c);
            } else {
                break;
            }
        }
        if !seg.is_empty() {
            name.push_str("::");
            name.push_str(&seg);
        }
    }
    Some(name)
}

/// The entries' blocks in name order: the sort, which changes no text, only
/// the order the entries sit in.
fn sorted_block(entries: &[Entry]) -> Vec<String> {
    let mut idx: Vec<usize> = (0..entries.len()).collect();
    idx.sort_by(|&a, &b| entries[a].name.cmp(&entries[b].name));
    idx.into_iter()
        .flat_map(|i| entries[i].block.iter().cloned())
        .collect()
}

fn names(entries: &[Entry]) -> Vec<&str> {
    entries.iter().map(|e| e.name.as_str()).collect()
}

fn sha256_hex(text: &str) -> String {
    let digest = Sha256::digest(text.as_bytes());
    let mut out = String::with_capacity(64);
    for b in digest.iter() {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

// --------------------------------------------------------------------------
// measure
// --------------------------------------------------------------------------

#[derive(Default)]
struct Stats {
    hunks: usize,
    commits: usize,
    added: i64,
    removed: i64,
}

/// Parse a hunk header's two start lines out of the text after its `@@`.
fn hunk_starts(rest: &str) -> Option<(usize, usize)> {
    let b = rest.as_bytes();
    let mut i = 0;
    let expect = |b: &[u8], i: &mut usize, c: u8| -> Option<()> {
        if *i < b.len() && b[*i] == c {
            *i += 1;
            Some(())
        } else {
            None
        }
    };
    expect(b, &mut i, b' ')?;
    expect(b, &mut i, b'-')?;
    let (old, i2) = parse_num(b, i)?;
    i = i2;
    if i < b.len() && b[i] == b',' {
        i += 1;
        let (_, i2) = parse_num(b, i)?;
        i = i2;
    }
    expect(b, &mut i, b' ')?;
    expect(b, &mut i, b'+')?;
    let (new, i2) = parse_num(b, i)?;
    i = i2;
    if i < b.len() && b[i] == b',' {
        i += 1;
        let (_, i2) = parse_num(b, i)?;
        i = i2;
    }
    expect(b, &mut i, b' ')?;
    expect(b, &mut i, b'@')?;
    expect(b, &mut i, b'@')?;
    Some((old, new))
}

fn parse_num(b: &[u8], mut i: usize) -> Option<(usize, usize)> {
    let start = i;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    if i == start {
        return None;
    }
    let text = std::str::from_utf8(&b[start..i]).ok()?;
    Some((text.parse().ok()?, i))
}

fn run_measure(
    root: &Path,
    rev: &str,
    since: &str,
    files: &[String],
    json: Option<&Path>,
) -> Result<(), String> {
    let mut results = serde_json::Map::new();
    for file in files {
        let log = git(
            root,
            &[
                "log",
                "--no-merges",
                &format!("--since={since}"),
                "--format=%H",
                rev,
                "--",
                file,
            ],
        )?;
        let shas: Vec<&str> = log.lines().filter(|l| !l.is_empty()).collect();
        let mut stats: BTreeMap<Key, Stats> = BTreeMap::new();
        let mut hunk_total = 0usize;
        for sha in &shas {
            let post = blob(root, sha, file)?;
            let pre = blob(root, &format!("{sha}^"), file)?;
            let sp = scan(&post)?;
            let sq = scan(&pre)?;
            let diff = git(
                root,
                &[
                    "diff",
                    "--no-color",
                    "--unified=3",
                    &format!("{sha}^"),
                    sha,
                    "--",
                    file,
                ],
            )?;
            let mut touched: BTreeMap<Key, BTreeSet<usize>> = BTreeMap::new();
            let mut added: BTreeMap<Key, i64> = BTreeMap::new();
            let mut removed: BTreeMap<Key, i64> = BTreeMap::new();
            let mut hunk_no = 0usize;
            let mut cur: Option<usize> = None;
            let mut old_line = 0usize;
            let mut new_line = 0usize;
            for line in diff.split('\n') {
                if let Some(rest) = line.strip_prefix("@@") {
                    if let Some((o, nw)) = hunk_starts(rest) {
                        hunk_no += 1;
                        hunk_total += 1;
                        old_line = o;
                        new_line = nw;
                        cur = Some(hunk_no);
                    }
                    continue;
                }
                let Some(cur) = cur else {
                    continue;
                };
                if line.starts_with('+') && !line.starts_with("+++") {
                    let key = sp
                        .owner
                        .get(new_line)
                        .copied()
                        .flatten()
                        .map(|x| key_of(&sp.items[x]))
                        .unwrap_or_else(no_key);
                    touched.entry(key.clone()).or_default().insert(cur);
                    *added.entry(key).or_default() += 1;
                    new_line += 1;
                } else if line.starts_with('-') && !line.starts_with("---") {
                    let key = sq
                        .owner
                        .get(old_line)
                        .copied()
                        .flatten()
                        .map(|x| key_of(&sq.items[x]))
                        .unwrap_or_else(no_key);
                    touched.entry(key.clone()).or_default().insert(cur);
                    *removed.entry(key).or_default() += 1;
                    old_line += 1;
                } else if line.starts_with(' ') || line.is_empty() {
                    old_line += 1;
                    new_line += 1;
                }
                // A line starting with '\\' is git's "no newline at end of
                // file" marker and moves no line number.
            }
            for (key, hunks) in &touched {
                let e = stats.entry(key.clone()).or_default();
                e.hunks += hunks.len();
                e.commits += 1;
            }
            for (key, cnt) in &added {
                if let Some(e) = stats.get_mut(key) {
                    e.added += cnt;
                }
            }
            for (key, cnt) in &removed {
                if let Some(e) = stats.get_mut(key) {
                    e.removed += cnt;
                }
            }
        }

        // The anchor image's own counts: the lines each item owns directly,
        // the lines that sit in no item, and the head before the first one.
        let anchor = blob(root, rev, file)?;
        let anchor_scan = scan(&anchor)?;
        let anchor_lines: Vec<&str> = anchor.split('\n').collect();
        let real = if anchor.ends_with('\n') {
            anchor_lines.len() - 1
        } else {
            anchor_lines.len()
        };
        let mut own: BTreeMap<Key, usize> = BTreeMap::new();
        let mut own_nb: BTreeMap<Key, usize> = BTreeMap::new();
        let mut unowned = 0usize;
        let mut unowned_nb = 0usize;
        for ln in 1..=real {
            match anchor_scan.owner[ln] {
                Some(x) => {
                    let key = key_of(&anchor_scan.items[x]);
                    *own.entry(key.clone()).or_default() += 1;
                    if !anchor_lines[ln - 1].trim().is_empty() {
                        *own_nb.entry(key).or_default() += 1;
                    }
                }
                None => {
                    unowned += 1;
                    if !anchor_lines[ln - 1].trim().is_empty() {
                        unowned_nb += 1;
                    }
                }
            }
        }
        let head = anchor_scan
            .items
            .iter()
            .map(|it| it.start)
            .min()
            .map(|m| m - 1);

        let mut rows: Vec<(&Key, &Stats)> = stats.iter().collect();
        rows.sort_by(|(ka, va), (kb, vb)| {
            vb.hunks
                .cmp(&va.hunks)
                .then(vb.commits.cmp(&va.commits))
                .then(ka.1.cmp(&kb.1))
        });
        println!(
            "=== {file}: {} commits, {hunk_total} hunks, {} distinct items",
            shas.len(),
            stats.len()
        );
        match head {
            Some(head) => println!(
                "    the anchor image is {real} lines: {unowned} in no item, {head} before the first item"
            ),
            None => println!("    the anchor image is {real} lines: {unowned} in no item"),
        }
        println!("| kind | place | hunks | commits | added | removed | own | own-nonblank |");
        println!("| --- | --- | --- | --- | --- | --- | --- | --- |");
        for (key, st) in rows.iter().take(30) {
            let (own_n, own_nb_n) = if key.0 == "<none>" {
                (unowned, unowned_nb)
            } else {
                (
                    own.get(*key).copied().unwrap_or(0),
                    own_nb.get(*key).copied().unwrap_or(0),
                )
            };
            println!(
                "| {} | {} | {} | {} | +{} | -{} | {} | {} |",
                key.0,
                place(key),
                st.hunks,
                st.commits,
                st.added,
                st.removed,
                own_n,
                own_nb_n
            );
        }
        println!();

        let items_json: Vec<serde_json::Value> = rows
            .iter()
            .map(|(key, st)| {
                serde_json::json!({
                    "hunks": st.hunks,
                    "commits": st.commits,
                    "added": st.added,
                    "removed": st.removed,
                    "kind": key.0,
                    "label": key.1,
                    "path": key.2,
                })
            })
            .collect();
        results.insert(
            file.clone(),
            serde_json::json!({
                "path": file,
                "commits": shas.len(),
                "hunks": hunk_total,
                "items": items_json,
            }),
        );
    }
    if let Some(path) = json {
        let text = serde_json::to_string_pretty(&serde_json::Value::Object(results))
            .map_err(|e| format!("could not serialise the report: {e}"))?;
        write_json_report(path, &text)?;
    }
    Ok(())
}

/// Writes the JSON report, creating the directory it goes in when the
/// recorded command's `--json` path sits under one a clean checkout does
/// not have: the ignored `.scratch/` is not committed, and without this the
/// command would fail after the whole measurement with a path it cannot
/// open.
fn write_json_report(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("could not create {}: {e}", parent.display()))?;
    }
    std::fs::write(path, text).map_err(|e| format!("could not write {}: {e}", path.display()))
}

/// The record's "place" column, rendered from the raw kind, label and
/// ancestor chain: `TerrainFrame::open_scene`, `request in answer`,
/// `tests::packet_kinds`.
fn place(key: &Key) -> String {
    if key.0 == "<none>" {
        return "(no item)".to_string();
    }
    let chain: Vec<&str> = key.2.iter().rev().map(String::as_str).collect();
    let chain = chain.join("::");
    if key.0 == "match" {
        if chain.is_empty() {
            key.1.clone()
        } else {
            format!("{} in {chain}", key.1)
        }
    } else if chain.is_empty() {
        key.1.clone()
    } else {
        format!("{chain}::{}", key.1)
    }
}

// --------------------------------------------------------------------------
// verify-move
// --------------------------------------------------------------------------

fn run_verify_move(root: &Path, sha: &str) -> Result<(), String> {
    let pre = blob(root, &format!("{sha}^"), FRAME)?;
    let post = blob(root, sha, FRAME)?;
    let moved = blob(root, sha, MOVED_FILE)?;
    let numstat = git(
        root,
        &[
            "diff",
            "--numstat",
            &format!("{sha}^"),
            sha,
            "--",
            FRAME,
            MOVED_FILE,
        ],
    )?;

    let mut fail = 0usize;
    let mut check = |cond: bool, what: String| {
        println!("  {} {what}", if cond { "ok  " } else { "FAIL" });
        if !cond {
            fail += 1;
        }
    };

    let orig: Vec<&str> = pre.split('\n').collect();
    let new: Vec<&str> = post.split('\n').collect();
    let moved_lines: Vec<&str> = moved.split('\n').collect();
    if RUN_END >= orig.len() {
        return Err(format!(
            "the pre-move file has {} split lines; the run needs up to {RUN_END}",
            orig.len()
        ));
    }
    let run: Vec<&str> = orig[RUN_START - 1..RUN_END].to_vec();
    check(
        run.len() == RUN_END - RUN_START + 1,
        format!("the run is {} lines", run.len()),
    );

    // 1. the moved text is byte-identical
    match moved_lines.iter().position(|&l| l == "impl TerrainFrame {") {
        Some(i) if i > 0 => {
            check(
                true,
                format!(
                    "scene_open.rs opens its `impl TerrainFrame {{` at line {}",
                    i + 1
                ),
            );
            let mut j = moved_lines.len();
            while j > 0 && moved_lines[j - 1].is_empty() {
                j -= 1;
            }
            let closed = j > 0 && moved_lines[j - 1] == "}";
            check(
                closed,
                "scene_open.rs closes its impl block with a column-0 brace".to_string(),
            );
            if closed {
                let body = &moved_lines[i + 1..j - 1];
                check(
                    body == run,
                    format!(
                        "the {} moved lines are byte-identical to {FRAME} lines {RUN_START}-{RUN_END}",
                        run.len()
                    ),
                );
                if body != run
                    && let Some((n, (a, b))) = body
                        .iter()
                        .zip(run.iter())
                        .enumerate()
                        .find(|(_, (a, b))| *a != *b)
                {
                    println!(
                        "    first difference at moved line {}: {a:?} vs {b:?}",
                        i + 2 + n
                    );
                }
            }
        }
        Some(_) => check(
            false,
            "scene_open.rs's `impl TerrainFrame {` is its first line".to_string(),
        ),
        None => check(
            false,
            "scene_open.rs holds no `impl TerrainFrame {` line".to_string(),
        ),
    }

    // 2. the post-move frame.rs is the pre-move file minus the run
    let mut rebuilt: Vec<&str> = orig[..RUN_START - 1].to_vec();
    rebuilt.extend_from_slice(&orig[RUN_END..]);
    check(
        rebuilt[RUN_START - 2] == "impl TerrainFrame {",
        format!(
            "ORIG line {} opens the impl the run sat inside",
            RUN_START - 1
        ),
    );
    check(
        rebuilt[RUN_START - 1].is_empty(),
        "the line the cut leaves behind is the blank".to_string(),
    );
    rebuilt.remove(RUN_START - 1);
    match rebuilt.iter().position(|&l| l == ANCHOR) {
        Some(k) => {
            check(
                k + 1 < rebuilt.len() && rebuilt[k + 1].is_empty(),
                "the declaration goes after the head's `pub use`".to_string(),
            );
            rebuilt.splice(k + 1..k + 1, DECL.iter().copied());
            check(
                rebuilt == new,
                "the post-move frame.rs equals the pre-move file minus the run, plus the declaration and the removed leftover blank"
                    .to_string(),
            );
            if rebuilt != new {
                if let Some((n, (a, b))) = rebuilt
                    .iter()
                    .zip(new.iter())
                    .enumerate()
                    .find(|(_, (a, b))| *a != *b)
                {
                    println!("    first difference at line {}: {a:?} vs {b:?}", n + 1);
                }
                println!(
                    "    lengths: rebuilt {}, on disk {}",
                    rebuilt.len(),
                    new.len()
                );
            }
        }
        None => check(false, format!("the pre-move file holds no `{ANCHOR}` line")),
    }

    // 3. nothing was rewritten
    let mut kept_orig: Vec<&str> = orig[..RUN_START - 1].to_vec();
    kept_orig.extend_from_slice(&orig[RUN_END..]);
    kept_orig.remove(RUN_START - 1);
    match new.iter().position(|&l| l == "mod scene_open;") {
        // The commit comes from the command line, so its shape is outside
        // input: a file that puts `mod scene_open;` inside the declaration
        // block's own lines reports a failed check rather than subtracting
        // past zero, which in a debug build panics and in a release build
        // wraps and then mis-slices.
        Some(at) => match at.checked_sub(DECL.len() - 1) {
            Some(decl_at) => {
                let mut stripped: Vec<&str> = new[..decl_at].to_vec();
                stripped.extend_from_slice(&new[decl_at + DECL.len()..]);
                check(
                    stripped == kept_orig,
                    "every line the move did not take is still there, in order, unedited"
                        .to_string(),
                );
            }
            None => check(
                false,
                format!(
                    "`mod scene_open;` sits at line {} of the post-move file, so the {}-line block above it would start before line 1",
                    at + 1,
                    DECL.len()
                ),
            ),
        },
        None => check(
            false,
            "the post-move file holds no `mod scene_open;` line".to_string(),
        ),
    }

    for line in numstat.lines() {
        println!("  numstat {line}");
    }
    println!();
    println!(
        "frame.rs: {} -> {} lines; scene_open.rs: {} lines; moved run: {} lines",
        real_lines(&orig),
        real_lines(&new),
        real_lines(&moved_lines),
        run.len()
    );
    if fail > 0 {
        Err(format!("{fail} check(s) failed"))
    } else {
        Ok(())
    }
}

fn real_lines(lines: &[&str]) -> usize {
    if lines.last() == Some(&"") {
        lines.len() - 1
    } else {
        lines.len()
    }
}

// --------------------------------------------------------------------------
// verify-sort
// --------------------------------------------------------------------------

/// The record's numbers, which the checks hold the commit to.
const VARIANTS: usize = 136;
const ARMS: usize = 135;
const SORTED_LINES: usize = 1577;

fn run_verify_sort(root: &Path, sha: &str) -> Result<(), String> {
    let pre = blob(root, &format!("{sha}^"), FRAME)?;
    let post = blob(root, sha, FRAME)?;
    let numstat = git(
        root,
        &["diff", "--numstat", &format!("{sha}^"), sha, "--", FRAME],
    )?;

    let mut sides = Vec::new();
    for (which, text) in [("before", &pre), ("after", &post)] {
        let sc = scan(text)?;
        let enum_it = one_item(
            &sc,
            |it| it.kind == "type" && it.label == "Request",
            which,
            "enum Request",
        )?;
        let match_it = one_item(
            &sc,
            |it| {
                it.kind == "match" && it.label == "request" && it.path.iter().any(|p| p == "answer")
            },
            which,
            "the `match request` in `fn answer`",
        )?;
        let lines: Vec<String> = text.split('\n').map(str::to_string).collect();
        let enum_entries = entries(&lines, enum_it.brace_line, enum_it.end, 4)?;
        let match_entries = entries(&lines, match_it.brace_line, match_it.end, 8)?;
        let enum_body: usize = enum_entries.iter().map(|e| e.block.len()).sum();
        let match_body: usize = match_entries.iter().map(|e| e.block.len()).sum();
        println!(
            "  {which}: `enum Request` lines {}-{}, {} entries, {} body lines; `match request` lines {}-{}, {} entries, {} body lines",
            enum_it.brace_line,
            enum_it.end,
            enum_entries.len(),
            enum_body,
            match_it.brace_line,
            match_it.end,
            match_entries.len(),
            match_body
        );
        sides.push((enum_entries, match_entries));
    }
    let (enum_before, match_before) = &sides[0];
    let (enum_after, match_after) = &sides[1];

    let mut fail = 0usize;
    let mut check = |cond: bool, what: String| {
        println!("  {} {what}", if cond { "ok  " } else { "FAIL" });
        if !cond {
            fail += 1;
        }
    };

    check(
        enum_before.len() == VARIANTS && enum_after.len() == VARIANTS,
        format!(
            "`enum Request` holds {} variants before and {} after, the record's {VARIANTS}",
            enum_before.len(),
            enum_after.len()
        ),
    );
    check(
        match_before.len() == ARMS && match_after.len() == ARMS,
        format!(
            "the `match request` holds {} arms before and {} after, the record's {ARMS}",
            match_before.len(),
            match_after.len()
        ),
    );
    for (what, enum_l, match_l) in [
        ("before", enum_before.as_slice(), match_before.as_slice()),
        ("after", enum_after.as_slice(), match_after.as_slice()),
    ] {
        let mut ns: Vec<&str> = names(enum_l);
        ns.extend(names(match_l));
        let dupes: BTreeSet<&&str> = ns
            .iter()
            .filter(|n| ns.iter().filter(|m| m == n).count() > 1)
            .collect();
        check(
            dupes.is_empty(),
            format!("no duplicate entry names {what}: {dupes:?}"),
        );
    }
    // Each list on its own is in name order after the write; the two lists
    // sort under different name shapes and are not one list between them.
    for (what, list) in [("enum", enum_after), ("match", match_after)] {
        let ns = names(list);
        let mut sorted = ns.clone();
        sorted.sort_unstable();
        check(
            ns == sorted,
            format!("the {what} list is in name order after the write"),
        );
    }
    // And the after image is the before image's entries in name order, line
    // for line: the sort permuted, and the permutation is the sort.
    let body = |list: &[Entry]| -> Vec<String> {
        list.iter().flat_map(|e| e.block.iter().cloned()).collect()
    };
    check(
        sorted_block(enum_before) == body(enum_after),
        "the `enum Request` after is the one before sorted into name order, line for line"
            .to_string(),
    );
    check(
        sorted_block(match_before) == body(match_after),
        "the `match request` after is the one before sorted into name order, line for line"
            .to_string(),
    );

    // The permutation: every entry's whole text — attributes and doc lines
    // above the name included — hashed before and after, the two multisets
    // equal. An arm body paired with a same-typed wrong pattern changes its
    // entry's text and cannot pass.
    let hash_multiset = |list: &[Entry]| -> BTreeMap<String, usize> {
        let mut m = BTreeMap::new();
        for e in list {
            *m.entry(sha256_hex(&e.block.join("\n"))).or_default() += 1;
        }
        m
    };
    let mut before_hashes = hash_multiset(enum_before);
    for (k, v) in hash_multiset(match_before) {
        *before_hashes.entry(k).or_default() += v;
    }
    let mut after_hashes = hash_multiset(enum_after);
    for (k, v) in hash_multiset(match_after) {
        *after_hashes.entry(k).or_default() += v;
    }
    let total_before: usize = before_hashes.values().sum();
    let total_after: usize = after_hashes.values().sum();
    check(
        before_hashes == after_hashes,
        format!(
            "the {total_before} entries hashed before and the {total_after} after form one multiset, the record's {} equal hashes and 0 mismatches",
            VARIANTS + ARMS
        ),
    );
    if before_hashes != after_hashes {
        for (h, c) in before_hashes.iter() {
            if after_hashes.get(h) != Some(c) {
                println!(
                    "    hash {h}: before {c}, after {}",
                    after_hashes.get(h).copied().unwrap_or(0)
                );
            }
        }
    }

    // The record's "1577 lines out and 1577 in".
    let mut numstat_ok = false;
    for line in numstat.lines() {
        let mut cols = line.split('\t');
        if let (Some(added), Some(removed), Some(path)) = (cols.next(), cols.next(), cols.next()) {
            println!("  numstat {line}");
            if path == FRAME
                && added == format!("{SORTED_LINES}")
                && removed == format!("{SORTED_LINES}")
            {
                numstat_ok = true;
            }
        }
    }
    check(
        numstat_ok,
        format!(
            "the sort is {SORTED_LINES} lines out and {SORTED_LINES} in, by the commit's own numstat"
        ),
    );

    println!();
    println!(
        "  first five after: {}",
        enum_after
            .iter()
            .take(5)
            .map(|e| e.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    );
    println!(
        "  last five after:  {}",
        enum_after
            .iter()
            .rev()
            .take(5)
            .map(|e| e.name.as_str())
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join(", ")
    );
    if fail > 0 {
        Err(format!("{fail} check(s) failed"))
    } else {
        Ok(())
    }
}

fn one_item<'a>(
    sc: &'a Scan,
    pred: impl Fn(&Item) -> bool,
    which: &str,
    what: &str,
) -> Result<&'a Item, String> {
    let found: Vec<&Item> = sc.items.iter().filter(|it| pred(it)).collect();
    match found.len() {
        1 => Ok(found[0]),
        n => Err(format!(
            "{which} image: {n} items match {what}; the check needs exactly one"
        )),
    }
}

// --------------------------------------------------------------------------
// the Q795b split: the areas, the move and its fidelity proof
// --------------------------------------------------------------------------

/// The visibility the move gives an item `crate::frame` held privately: the
/// frame module and its descendants, which is what `pub(super)` reads from a
/// child of the frame. An item that already carries a `pub` keeps the one it
/// has, so nothing outside the frame subtree gains a name.
const WIDEN: &str = "pub(super) ";

/// One child module of `crate::frame` and the top-level items of `frame.rs`
/// that move into it. An item is named by the `(kind, label)` the scan gives
/// it: a `struct` or an `enum` is kind `type`, and an `impl`'s label is its
/// rest. A merge that adds an item to an area adds a row here, and the command
/// finds it wherever the file now holds it.
struct Area {
    /// The command's argument and the child module's name.
    name: &'static str,
    /// The child module's path beside `frame.rs`.
    file: &'static str,
    /// The child file's module doc, one line per entry without its `//!`.
    doc: &'static [&'static str],
    /// Every top-level item that moves into this module.
    items: &'static [(&'static str, &'static str)],
}

/// Q795b's three areas, in the order the move map of
/// [docs/found/Q795.md](../../../docs/found/Q795.md) lists them. The map's
/// `impl Scene` feature-method row belongs to Q795b and Q795c between them and
/// its `main.rs` rows to Q795d, so neither is here.
const AREAS: [Area; 3] = [
    Area {
        name: "inbound",
        file: "crates/ferroan-scene/src/frame/inbound.rs",
        doc: &[
            "The inbound queue and its application: the posts the region's",
            "workers and its circuits queue, the match that applies one to the",
            "scene, a presence's attachment list and the avatar body state the",
            "frame steps.",
            "",
            "Q795b moved these out of `crate::frame` and edited no body, so a",
            "feature that edits one of them lands here and not in `frame.rs`,",
            "and a merge that changes one of them lands here too. The split",
            "command runs only against an unsplit `frame.rs`: once the move",
            "has landed, main's `frame.rs` declares this module and the command",
            "refuses it, so a later round resolves in the child modules, or",
            "restores the `frame.rs` from before the declarations landed and",
            "re-runs `split all`. Every item is",
            "`pub(super)`, which is the visibility a private item of",
            "`crate::frame` had before the move: the frame module and its",
            "descendants, and no one else. The measurement behind the split and",
            "the rest of the map are in",
            "[docs/found/Q795.md](../../../../docs/found/Q795.md).",
        ],
        items: &[
            ("type", "Inbound"),
            ("type", "Interest"),
            ("type", "AttachmentList"),
            ("impl", "AttachmentList"),
            ("type", "Avatar"),
            ("fn", "apply"),
            ("fn", "apply_inbound"),
            ("impl", "Avatar"),
        ],
    },
    Area {
        name: "scene_state",
        file: "crates/ferroan-scene/src/frame/scene_state.rs",
        doc: &[
            "The scene's own state: `Scene` and its fields, the queue slots",
            "that bound the region's worker doors, the script frame's clock and",
            "the bridge the script thread's scene calls ride.",
            "",
            "Q795b moved these out of `crate::frame` and edited no body, so a",
            "feature that edits one of them lands here and not in `frame.rs`,",
            "and a merge that changes one of them lands here too. The split",
            "command runs only against an unsplit `frame.rs`: once the move",
            "has landed, main's `frame.rs` declares this module and the command",
            "refuses it, so a later round resolves in the child modules, or",
            "restores the `frame.rs` from before the declarations landed and",
            "re-runs `split all`. Every item is",
            "`pub(super)`, which is the visibility a private item of",
            "`crate::frame` had before the move: the frame module and its",
            "descendants, and no one else. For a struct that is the field's own",
            "scope too, so `Scene`'s fields read from here exactly as they read",
            "from `frame.rs`. The measurement behind the split and the rest of",
            "the map are in",
            "[docs/found/Q795.md](../../../../docs/found/Q795.md).",
        ],
        items: &[
            ("type", "Scene"),
            ("type", "AppearanceTiming"),
            ("type", "RezTicket"),
            ("impl", "RezTicket"),
            ("impl", "Drop for RezTicket"),
            ("type", "TakeSlot"),
            ("impl", "TakeSlot"),
            ("impl", "Drop for TakeSlot"),
            ("type", "BuySlot"),
            ("impl", "BuySlot"),
            ("impl", "Drop for BuySlot"),
            ("type", "NotecardSlot"),
            ("impl", "NotecardSlot"),
            ("impl", "Drop for NotecardSlot"),
            ("type", "FrameScriptClock"),
            ("impl", "FrameScriptClock"),
            ("type", "FrameBridge"),
            ("impl", "SceneBridge for FrameBridge"),
            ("const", "NO_RUNTIME_MARK"),
            ("impl", "FrameBridge"),
        ],
    },
    Area {
        name: "run",
        file: "crates/ferroan-scene/src/frame/run.rs",
        doc: &[
            "The frame loop itself: the thread's `run`, the tick it drives, the",
            "wake it waits for, and the two physics hand-offs it makes.",
            "",
            "Q795b moved these out of `crate::frame` and edited no body, so a",
            "feature that edits one of them lands here and not in `frame.rs`,",
            "and a merge that changes one of them lands here too. The split",
            "command runs only against an unsplit `frame.rs`: once the move",
            "has landed, main's `frame.rs` declares this module and the command",
            "refuses it, so a later round resolves in the child modules, or",
            "restores the `frame.rs` from before the declarations landed and",
            "re-runs `split all`. Every item is",
            "`pub(super)`, which is the visibility a private item of",
            "`crate::frame` had before the move: the frame module and its",
            "descendants, and no one else. The measurement behind the split and",
            "the rest of the map are in",
            "[docs/found/Q795.md](../../../../docs/found/Q795.md).",
        ],
        items: &[
            ("fn", "next_tick"),
            ("fn", "sync_prim_bodies"),
            ("fn", "hand_to_physics"),
            ("fn", "run"),
            ("fn", "tick"),
            ("fn", "may_wait_for"),
        ],
    },
];

/// The line the Q795b declarations go after, which is Q795a's child module.
const DECL_ANCHOR: &str = "mod scene_open;";

/// The comment the Q795b declarations carry, one line per entry.
const DECL_DOC: [&str; 12] = [
    "// Q795b: the areas that moved out of this file, one child module per area.",
    "// Every item a move took out is `pub(super)` in its own, which is the",
    "// visibility a private item of `crate::frame` had, and each is re-bound",
    "// below so the frame's own code, the region's scene-open run and this",
    "// file's tests reach it by the name it had; a name only the tests reach is",
    "// gated, so a non-test build warns of nothing. The move is re-runnable",
    "// only while the branch carrying it is unmerged: `cargo xtask frame-split",
    "// split <area>` reads an unsplit `frame.rs` and rewrites the child modules",
    "// from it, and refuses a file that already declares the areas' modules,",
    "// as this file does once the move has run; a later round resolves in the",
    "// child modules or restores the unsplit base and re-runs. The rest of the",
    "// map is in docs/found/Q795.md.",
];

/// One `use` the frame's own code, the region's scene-open run or the frame's
/// tests need for an item a child module now holds.
struct Binding {
    module: &'static str,
    name: String,
    /// Set when only test code reaches the name, so a non-test build sees no
    /// import and warns of none.
    cfg_test: bool,
}

/// One `use` a child module needs for an item a *sibling* child module holds,
/// which the frame's own bindings do not cover in a production build.
struct Sibling {
    area: usize,
    module: &'static str,
    name: String,
    cfg_test: bool,
}

pub(crate) fn split(args: &[&str]) -> ExitCode {
    let mut list = false;
    let mut want: Vec<&'static str> = Vec::new();
    for arg in args {
        match *arg {
            "--list" => list = true,
            "all" => {
                for area in AREAS.iter().map(|a| a.name) {
                    if !want.contains(&area) {
                        want.push(area);
                    }
                }
            }
            other => match AREAS.iter().find(|a| a.name == other) {
                Some(area) => {
                    if !want.contains(&area.name) {
                        want.push(area.name);
                    }
                }
                None => return split_usage(&format!("unknown area {other}")),
            },
        }
    }
    if !list && want.is_empty() {
        return split_usage("split needs at least one area: inbound, scene_state, run or all");
    }
    let root = repo_root();
    match compute_split(&root, &want, list) {
        Ok(plan) => {
            for line in &plan.report {
                println!("{line}");
            }
            for warning in &plan.warnings {
                println!("{warning}");
            }
            if list {
                return ExitCode::SUCCESS;
            }
            // The formatter's edition is read before anything is written, so a
            // manifest this command cannot read fails the run with the tree
            // untouched.
            let edition = match workspace_edition(&root) {
                Ok(edition) => edition,
                Err(problem) => {
                    eprintln!("frame-split split: {problem}");
                    return ExitCode::FAILURE;
                }
            };
            let frame = root.join(FRAME);
            // The pre-run image of every file this command is about to write,
            // so a formatter failure can put the tree back exactly as the run
            // found it. `frame.rs` exists -- the plan was computed from it --
            // and a child module the tree does not hold yet is recorded as
            // absent, which the restore removes again.
            let original_frame = match std::fs::read_to_string(&frame) {
                Ok(text) => text,
                Err(error) => {
                    eprintln!(
                        "frame-split split: cannot read {} for the restore image: {error}",
                        frame.display()
                    );
                    return ExitCode::FAILURE;
                }
            };
            let mut original_children: Vec<(&'static str, Option<String>)> = Vec::new();
            for &(path, _) in &plan.children {
                let target = root.join(path);
                match std::fs::read_to_string(&target) {
                    Ok(text) => original_children.push((path, Some(text))),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        original_children.push((path, None));
                    }
                    Err(error) => {
                        eprintln!(
                            "frame-split split: cannot read {} for the restore image: {error}",
                            target.display()
                        );
                        return ExitCode::FAILURE;
                    }
                }
            }
            let rustfmt = env::var_os("RUSTFMT")
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| std::path::PathBuf::from("rustfmt"));
            write_and_format(
                &root,
                &frame,
                &plan,
                &original_frame,
                &original_children,
                &edition,
                &rustfmt,
            )
        }
        Err(text) => {
            eprintln!("frame-split split: {text}");
            ExitCode::FAILURE
        }
    }
}

fn split_usage(problem: &str) -> ExitCode {
    eprintln!("frame-split split: {problem}");
    eprintln!("usage: cargo xtask frame-split split [--list] <inbound|scene_state|run|all>...");
    ExitCode::from(2)
}

/// The workspace's Rust edition, read from the root manifest's
/// `[workspace.package]` table. The formatter must parse the written files
/// under the crate's own edition: `rustfmt` defaults to 2015, under which the
/// frame's `async` is not a keyword and the files would not parse, and a
/// hardcoded edition in this command would go stale the day the workspace
/// moves.
pub(crate) fn workspace_edition(root: &Path) -> Result<String, String> {
    let path = root.join("Cargo.toml");
    let text = std::fs::read_to_string(&path)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    let mut in_table = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_table = trimmed == "[workspace.package]";
            continue;
        }
        if !in_table || !trimmed.starts_with("edition") {
            continue;
        }
        let rest = &trimmed["edition".len()..];
        if rest.starts_with(|c: char| c.is_alphanumeric() || c == '_') {
            continue;
        }
        let value = rest.trim();
        let Some(value) = value.strip_prefix('=').map(str::trim) else {
            return Err(format!(
                "{}: the edition line is not `edition = \"...\"`",
                path.display()
            ));
        };
        let Some(value) = value.strip_prefix('"') else {
            return Err(format!(
                "{}: the edition is not a quoted string",
                path.display()
            ));
        };
        let Some((value, _)) = value.rsplit_once('"') else {
            return Err(format!(
                "{}: the edition string is not closed",
                path.display()
            ));
        };
        if value.is_empty() {
            return Err(format!("{}: the edition is empty", path.display()));
        }
        return Ok(value.to_string());
    }
    Err(format!(
        "{} holds no edition under [workspace.package]",
        path.display()
    ))
}

/// Put every file the run wrote back exactly as the run found it, so a failed
/// formatter does not leave a half-split tree that the command's own refusal
/// will not accept on the next run. A child module the run created and the
/// tree did not hold before is removed again. The returned list names every
/// file the restore itself could not write or remove.
fn restore_tree(
    root: &Path,
    frame: &Path,
    original_frame: &str,
    children: &[(&'static str, Option<String>)],
) -> Vec<String> {
    let mut failures = Vec::new();
    if let Err(error) = std::fs::write(frame, original_frame) {
        failures.push(format!("{}: {error}", frame.display()));
    }
    for (path, before) in children {
        let target = root.join(path);
        let result = match before {
            Some(text) => std::fs::write(&target, text),
            None => match std::fs::remove_file(&target) {
                Ok(()) => Ok(()),
                // The run never created it, so there is nothing to remove.
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(error) => Err(error),
            },
        };
        if let Err(error) = result {
            failures.push(format!("{path}: {error}"));
        }
    }
    failures
}

/// Report a failed run and put the tree back: every failure after the pre-run
/// images are captured -- a write that failed half way or outright, a formatter
/// that failed or was missing -- returns the tree to its pre-run state, and
/// names every file the restore itself could not write or remove.
fn fail_restored(
    root: &Path,
    frame: &Path,
    original_frame: &str,
    children: &[(&'static str, Option<String>)],
    problem: &str,
) -> ExitCode {
    eprintln!("frame-split split: {problem}");
    let failures = restore_tree(root, frame, original_frame, children);
    if failures.is_empty() {
        eprintln!("frame-split split: every file is back as the run found it");
    } else {
        eprintln!("frame-split split: the restore failed for:");
        for failure in &failures {
            eprintln!("  {failure}");
        }
    }
    ExitCode::FAILURE
}

/// Write the plan's files, format what was written and nothing else, and
/// report what the formatter re-wrote. Every failure after the pre-run
/// images are captured -- a write that failed half way or outright, a
/// formatter that exited badly or could not run -- folds into the one
/// `problem` and restores the tree through the one `fail_restored` call
/// below, so the restore wiring is a single path and the committed
/// formatter-failure test reddens if that call is dropped. The returned
/// exit code is the command's own: FAILURE on the shared path, SUCCESS
/// otherwise.
fn write_and_format(
    root: &Path,
    frame: &Path,
    plan: &Plan,
    original_frame: &str,
    original_children: &[(&'static str, Option<String>)],
    edition: &str,
    rustfmt: &Path,
) -> ExitCode {
    let mut problem: Option<String> = None;
    if let Err(error) = std::fs::write(frame, &plan.frame_out) {
        problem = Some(format!("cannot write {}: {error}", frame.display()));
    }
    if problem.is_none() {
        for (path, text) in &plan.children {
            if let Err(error) = std::fs::write(root.join(path), text) {
                problem = Some(format!("cannot write {path}: {error}"));
                break;
            }
        }
    }
    let mut written: Vec<(String, String)> = Vec::new();
    if problem.is_none() {
        println!(
            "wrote {} and {}",
            frame.display(),
            plan.children
                .iter()
                .map(|(p, _)| *p)
                .collect::<Vec<_>>()
                .join(", ")
        );
        // Then the formatter, over the files this command wrote and no
        // others, so the report below is complete by construction:
        // `rustfmt` on the written paths with `skip_children`, which stops
        // it following a `mod` declaration into `scene_open.rs`, the test
        // files or anything else the command did not write, and the
        // workspace edition read from the root manifest, since rustfmt's
        // 2015 default does not parse this crate's `async`. rustfmt
        // formats each file on its own text, the edition and the config it
        // is given, and the repository holds no rustfmt.toml, so the wrap
        // is the one `cargo fmt -p ferroan-scene` would leave on these
        // files and the result is what `cargo xtask check`'s `fmt --check`
        // accepts. A widened field line can cross the width limit, and the
        // wrap of it is rustfmt's and not this command's: the command
        // reports the lines it changed rather than guessing them.
        written.push((
            FRAME.to_string(),
            std::fs::read_to_string(frame).unwrap_or_default(),
        ));
        for (path, _) in &plan.children {
            written.push((
                (*path).to_string(),
                std::fs::read_to_string(root.join(path)).unwrap_or_default(),
            ));
        }
        let status = Command::new(rustfmt)
            .arg("--edition")
            .arg(edition)
            .arg("--config")
            .arg("skip_children=true")
            .args(written.iter().map(|(path, _)| path.as_str()))
            .current_dir(root)
            .status();
        match status {
            Ok(status) if status.success() => {}
            Ok(status) => problem = Some(format!("rustfmt exited with {status}")),
            Err(error) => problem = Some(format!("could not run rustfmt: {error}")),
        }
    }
    if let Some(problem) = problem {
        return fail_restored(root, frame, original_frame, original_children, &problem);
    }
    let mut changed = 0usize;
    for (path, before) in &written {
        let after = std::fs::read_to_string(root.join(path)).unwrap_or_default();
        // A multiset difference, not a positional one: the formatter
        // splits a line into two, which moves every line below it and
        // would read as a change to all of them.
        let mut want: BTreeMap<&str, usize> = BTreeMap::new();
        for line in after.lines() {
            *want.entry(line).or_default() += 1;
        }
        let mut diffs = 0usize;
        for line in before.lines() {
            match want.get_mut(line) {
                Some(0) | None => diffs += 1,
                Some(n) => *n -= 1,
            }
        }
        if diffs > 0 {
            println!("  rustfmt re-wrote {diffs} line(s) of {path}");
            changed += diffs;
        }
    }
    println!("rustfmt changed {changed} line(s) in total");
    ExitCode::SUCCESS
}

/// One located item: the area it moves to and its range in `frame.rs`.
pub(crate) struct Placed {
    pub(crate) area: usize,
    pub(crate) kind: &'static str,
    pub(crate) label: String,
    pub(crate) start: usize,
    pub(crate) end: usize,
}

/// Everything the split computed. Writing is the caller's, so nothing reaches
/// the tree until every line is known and proven.
struct Plan {
    frame_out: String,
    children: Vec<(&'static str, String)>,
    report: Vec<String>,
    /// Lines the run names for the round to check after it: a child module
    /// sits one directory deeper than `frame.rs`, so a file-relative path
    /// the moved text carries -- a doc link, an include -- re-bases there.
    warnings: Vec<String>,
}

fn compute_split(root: &Path, want: &[&str], list: bool) -> Result<Plan, String> {
    let path = root.join(FRAME);
    let text = std::fs::read_to_string(&path)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    if !text.ends_with('\n') {
        return Err(format!("{FRAME} does not end with a newline"));
    }
    let scanned = scan(&text)?;
    let orig: Vec<&str> = text.split('\n').collect();
    let nlines = orig.len() - 1;
    let top: Vec<&Item> = scanned
        .items
        .iter()
        .filter(|it| it.path.is_empty())
        .collect();
    // A file that already declares one of the areas' modules is the split
    // image: this branch's own `frame.rs` once the move has run, and
    // origin/main's once the move has landed. The command regenerates all four
    // files from an unsplit base, and inserting the declarations a second time
    // would leave the earlier block behind, so refuse instead -- and name a
    // recovery that can run, which a landed main's current `frame.rs` is not.
    for area in AREAS.iter().filter(|a| want.contains(&a.name)) {
        let decl = format!("mod {};", area.name);
        if orig.contains(&decl.as_str()) {
            return Err(format!(
                "{FRAME} already declares `{decl}`, so this is the split image and holds none \
                 of the items left to cut: the command regenerates the child modules from an \
                 unsplit base, so restore the `frame.rs` from before the declarations landed \
                 -- the merge base's, for instance -- and run `split all`, or edit the child \
                 modules directly."
            ));
        }
    }
    if list {
        let mut report = vec![format!("the {} top-level items of {FRAME}:", top.len())];
        for it in &top {
            report.push(format!(
                "{:>6}-{:<6} {:<6} {} ({} lines)",
                it.start,
                it.end,
                it.kind,
                it.label,
                it.end - it.start + 1
            ));
        }
        return Ok(Plan {
            frame_out: String::new(),
            children: Vec::new(),
            report,
            warnings: Vec::new(),
        });
    }

    // ------------------------------------------------------------------
    // locate the areas' items
    // ------------------------------------------------------------------
    let mut placed: Vec<Placed> = Vec::new();
    for (ai, area) in AREAS.iter().enumerate() {
        if !want.contains(&area.name) {
            continue;
        }
        for (kind, label) in area.items {
            let hits: Vec<&&Item> = top
                .iter()
                .filter(|it| it.kind == *kind && it.label == *label)
                .collect();
            match hits.len() {
                1 => placed.push(Placed {
                    area: ai,
                    kind,
                    label: (*label).to_string(),
                    start: hits[0].start,
                    end: hits[0].end,
                }),
                0 => {
                    return Err(format!(
                        "the `{}` area names a top-level `{kind}` `{label}` this file does not \
                         hold: the file is already split, or the area's row is stale. \
                         `split --list` prints every top-level item.",
                        area.name
                    ));
                }
                n => {
                    return Err(format!(
                        "the `{}` area's `{kind}` `{label}` matches {n} top-level items; the \
                         split needs exactly one",
                        area.name
                    ));
                }
            }
        }
    }
    placed.sort_by_key(|p| p.start);
    for pair in placed.windows(2) {
        if pair[1].start <= pair[0].end {
            return Err(format!(
                "moved ranges overlap: {}-{} and {}-{}",
                pair[0].start, pair[0].end, pair[1].start, pair[1].end
            ));
        }
    }

    // ------------------------------------------------------------------
    // classify every line: test code, an enum's body, a child module's
    // ------------------------------------------------------------------
    let mut is_test = vec![false; nlines + 2];
    let mut in_enum = vec![false; nlines + 2];
    for it in &top {
        let stop = it.end.min(nlines + 1);
        if gated_test(&orig, it) {
            for slot in is_test.iter_mut().take(stop + 1).skip(it.start) {
                *slot = true;
            }
        }
        if decl_is(&orig, it, "enum") {
            for slot in in_enum.iter_mut().take(stop + 1).skip(it.start) {
                *slot = true;
            }
        }
    }
    let mut area_of = vec![None; nlines + 2];
    for p in &placed {
        let stop = p.end.min(nlines + 1);
        for slot in area_of.iter_mut().take(stop + 1).skip(p.start) {
            *slot = Some(p.area);
        }
    }

    // The names the move takes out of `crate::frame`: every moved type,
    // function and constant. An `impl` adds no name of its own.
    let mut names: Vec<(String, usize)> = Vec::new();
    for p in &placed {
        if matches!(p.kind, "type" | "fn" | "const" | "macro") {
            names.push((p.label.clone(), p.area));
        }
    }
    names.sort();
    names.dedup();

    // ------------------------------------------------------------------
    // who reads each name: the frame's own code, the scene-open run Q795a
    // moved out (production), the test module and its files (test code)
    // ------------------------------------------------------------------
    let frame_code = neutralised_lines(&text)?;
    let src = root
        .join(FRAME)
        .parent()
        .map(std::path::Path::to_path_buf)
        .ok_or_else(|| format!("{FRAME} has no parent directory"))?;
    let open_text = std::fs::read_to_string(src.join("frame").join("scene_open.rs"))
        .map_err(|error| format!("cannot read frame/scene_open.rs: {error}"))?;
    let open_code = neutralised_lines(&open_text)?;
    let mut test_code: Vec<Vec<String>> = Vec::new();
    let tests_dir = src.join("frame").join("tests");
    let mut test_files: Vec<String> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&tests_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|x| x == "rs")
                && let Some(name) = path.file_name().and_then(|n| n.to_str())
            {
                test_files.push(name.to_string());
            }
        }
    }
    test_files.sort();
    for name in &test_files {
        let text = std::fs::read_to_string(tests_dir.join(name))
            .map_err(|error| format!("cannot read frame/tests/{name}: {error}"))?;
        test_code.push(neutralised_lines(&text)?);
    }

    let mut bindings: Vec<Binding> = Vec::new();
    for (name, area) in &names {
        let own = placed.iter().find(|p| {
            p.area == *area
                && p.label == *name
                && matches!(p.kind, "type" | "fn" | "const" | "macro")
        });
        let (own_start, own_end) = own.map(|p| (p.start, p.end)).unwrap_or((0, 0));
        let mut prod = 0usize;
        let mut test = 0usize;
        for ln in 1..=nlines {
            if area_of[ln].is_some() || in_enum[ln] {
                continue;
            }
            if own_start <= ln && ln <= own_end {
                continue;
            }
            let c = count_refs(&frame_code[ln - 1], name);
            if c == 0 {
                continue;
            }
            if is_test[ln] {
                test += c;
            } else {
                prod += c;
            }
        }
        let open: usize = open_code.iter().map(|l| count_refs(l, name)).sum();
        let in_tests: usize = test_code
            .iter()
            .flat_map(|lines| lines.iter())
            .map(|l| count_refs(l, name))
            .sum();
        if prod > 0 || open > 0 {
            bindings.push(Binding {
                module: AREAS[*area].name,
                name: name.clone(),
                cfg_test: false,
            });
        } else if test > 0 || in_tests > 0 {
            bindings.push(Binding {
                module: AREAS[*area].name,
                name: name.clone(),
                cfg_test: true,
            });
        }
    }

    // A child module binds a sibling's item itself when the frame does not bind
    // it plainly: the frame's `#[cfg(test)]` binding is not there in a
    // production build, and the child's own reference may be.
    let mut siblings: Vec<Sibling> = Vec::new();
    for (name, owner) in &names {
        if bindings.iter().any(|b| b.name == *name && !b.cfg_test) {
            continue;
        }
        for (ci, area) in AREAS.iter().enumerate() {
            if ci == *owner || !want.contains(&area.name) {
                continue;
            }
            let mut hits = 0usize;
            let mut test_only = true;
            for p in placed.iter().filter(|p| p.area == ci) {
                if p.label == *name {
                    continue;
                }
                for ln in p.start..=p.end.min(nlines + 1) {
                    if in_enum[ln] {
                        continue;
                    }
                    let c = count_refs(&frame_code[ln - 1], name);
                    if c > 0 {
                        hits += c;
                        if !is_test[ln] {
                            test_only = false;
                        }
                    }
                }
            }
            if hits > 0 {
                siblings.push(Sibling {
                    area: ci,
                    module: AREAS[*owner].name,
                    name: name.clone(),
                    cfg_test: test_only,
                });
            }
        }
    }
    siblings.sort_by(|a, b| (&a.area, &a.name).cmp(&(&b.area, &b.name)));

    // ------------------------------------------------------------------
    // the child files: the moved items in file order, widened, with the
    // blank line between them the source holds
    // ------------------------------------------------------------------
    let mut children: Vec<(&'static str, String)> = Vec::new();
    let mut report: Vec<String> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    let mut moved_lines = 0usize;
    let mut widened = 0usize;
    let mut proven = 0usize;
    for (ai, area) in AREAS.iter().enumerate() {
        if !want.contains(&area.name) {
            continue;
        }
        let mine: Vec<&Placed> = placed.iter().filter(|p| p.area == ai).collect();
        let mut out = String::new();
        out.push_str("// Copyright (c) 2026 Ferroan contributors\n");
        out.push_str("// SPDX-License-Identifier: MIT\n");
        out.push('\n');
        for line in area.doc {
            if line.is_empty() {
                out.push_str("//!\n");
            } else {
                out.push_str("//! ");
                out.push_str(line);
                out.push('\n');
            }
        }
        out.push('\n');
        // The siblings' own uses go before the glob, which is the order
        // `cargo fmt` leaves them in.
        for sib in siblings.iter().filter(|s| s.area == ai) {
            if sib.cfg_test {
                out.push_str("#[cfg(test)]\n");
            }
            out.push_str(&format!("use super::{}::{};\n", sib.module, sib.name));
        }
        out.push_str("use super::*;\n");
        out.push('\n');
        let mut area_lines = 0usize;
        let mut area_widened = 0usize;
        for (i, p) in mine.iter().enumerate() {
            if i > 0 {
                out.push('\n');
            }
            let (block, n, ok) = moved_and_widened(&orig, p)?;
            if !ok {
                return Err(format!(
                    "the {}-{} item changed by more than the inserted `{WIDEN}`",
                    p.start, p.end
                ));
            }
            // A file-relative path in the moved text -- a doc link, an
            // `include_str!` -- resolves against the file that holds it, and
            // the child sits one directory deeper than `frame.rs`. The move
            // copies the item verbatim, so the run cannot tell which relative
            // paths mean to re-base and which are resolved at runtime against
            // the working directory; it names every moved line that carries
            // one and leaves the check to the round.
            for (i, line) in block.iter().enumerate() {
                if line.contains("../") {
                    warnings.push(format!(
                        "  warning: {} `{}` `{}` carries `{}` at frame line {}; a child \
                         module sits one directory deeper than {FRAME}, so a file-relative \
                         path there -- a doc link, an include -- needs one more `../` level; \
                         check {} after the run",
                        area.name,
                        p.kind,
                        p.label,
                        line.trim(),
                        p.start + i,
                        area.file
                    ));
                }
            }
            area_lines += p.end - p.start + 1;
            area_widened += n;
            widened += n;
            proven += 1;
            for line in &block {
                out.push_str(line);
                out.push('\n');
            }
        }
        moved_lines += area_lines;
        children.push((area.file, out));
        report.push(format!(
            "  {}: {} items, {} lines, {} widened",
            area.name,
            mine.len(),
            area_lines,
            area_widened
        ));
    }

    // ------------------------------------------------------------------
    // the frame's own file: the moved runs out, each with the blank line the
    // cut leaves behind, and the declarations in Q795a's place
    // ------------------------------------------------------------------
    let anchor = orig.iter().position(|l| *l == DECL_ANCHOR).ok_or_else(|| {
        format!("{FRAME} holds no `{DECL_ANCHOR}` line to declare the modules after")
    })?;
    let mut drop_line = vec![false; nlines + 2];
    for p in &placed {
        let stop = p.end.min(nlines + 1);
        for slot in drop_line.iter_mut().take(stop + 1).skip(p.start) {
            *slot = true;
        }
        // The blank line the cut leaves behind goes with the run, so two
        // neighbours keep the one blank between them.
        let after = p.end + 1;
        if after <= nlines && orig[after - 1].trim().is_empty() {
            drop_line[after] = true;
        }
    }
    let mut frame_out = String::new();
    for (i, line) in orig.iter().enumerate().take(nlines) {
        let ln = i + 1;
        if drop_line[ln] {
            continue;
        }
        frame_out.push_str(line);
        frame_out.push('\n');
        if ln == anchor + 1 {
            // A blank line and this comment keep Q795a's declaration and Q795b's
            // two runs, so `cargo fmt` sorts each on its own and Q795a's comment
            // still names only its own module.
            frame_out.push('\n');
            for line in DECL_DOC {
                frame_out.push_str(line);
                frame_out.push('\n');
            }
            let mut mods: Vec<&str> = AREAS
                .iter()
                .filter(|a| want.contains(&a.name))
                .map(|a| a.name)
                .collect();
            mods.sort_unstable();
            for name in mods {
                frame_out.push_str(&format!("mod {name};\n"));
            }
            frame_out.push('\n');
            // One `use` per line in path order, which is the order
            // `cargo fmt` leaves them in: with the default
            // `imports_granularity = "Preserve"` it neither merges nor splits
            // these, and each stays inside the line width.
            let mut sorted: Vec<&Binding> = bindings.iter().collect();
            sorted.sort_by(|a, b| (a.module, &a.name).cmp(&(b.module, &b.name)));
            for b in sorted {
                if b.cfg_test {
                    frame_out.push_str("#[cfg(test)]\n");
                }
                frame_out.push_str(&format!("use {}::{};\n", b.module, b.name));
            }
        }
    }
    let dropped: usize = drop_line.iter().filter(|&&d| d).count();
    report.push(format!(
        "  {FRAME}: {} lines moved out, {} dropped with them, {} lines widened across \
         {proven} items, {} frame bindings ({} gated), {} sibling bindings",
        moved_lines,
        dropped - moved_lines,
        widened,
        bindings.len(),
        bindings.iter().filter(|b| b.cfg_test).count(),
        siblings.len()
    ));
    for b in &bindings {
        report.push(format!(
            "  binding{}: use {}::{};",
            if b.cfg_test { " (test only)" } else { "" },
            b.module,
            b.name
        ));
    }
    for s in &siblings {
        report.push(format!(
            "  sibling in {}{}: use super::{}::{};",
            AREAS[s.area].name,
            if s.cfg_test { " (test only)" } else { "" },
            s.module,
            s.name
        ));
    }
    Ok(Plan {
        frame_out,
        children,
        report,
        warnings,
    })
}

/// The item's text as the file holds it, widened, and whether every widened
/// line is the original with `WIDEN` inserted after its indent and nothing
/// else touched.
pub(crate) fn moved_and_widened(
    orig: &[&str],
    p: &Placed,
) -> Result<(Vec<String>, usize, bool), String> {
    if p.end >= orig.len() {
        return Err(format!(
            "the item at {}-{} runs past the file's {} lines",
            p.start,
            p.end,
            orig.len()
        ));
    }
    let source: Vec<String> = orig[p.start - 1..p.end]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let mut block = source.clone();
    let n = widen_block(&mut block, p.kind)?;
    let mut ok = true;
    for (before, after) in source.iter().zip(block.iter()) {
        if before == after {
            continue;
        }
        if *after != widen_line(before) {
            ok = false;
        }
    }
    if block.len() != source.len() {
        ok = false;
    }
    Ok((block, n, ok))
}

/// Give an item the visibility it had in `crate::frame`, and return how many
/// lines changed. A trait `impl` keeps the trait's own visibility on its
/// methods, so only an inherent `impl`'s are widened.
fn widen_block(block: &mut [String], kind: &str) -> Result<usize, String> {
    let Some(di) = block.iter().position(|l| decl_keyword(l).is_some()) else {
        return Err("the moved item holds no declaration line".to_string());
    };
    let mut n = 0usize;
    let keyword = decl_keyword(&block[di]).unwrap_or("");
    match kind {
        "impl" => {
            let header = block[di].trim_start();
            let rest = header.strip_prefix("impl").unwrap_or("");
            let trait_impl = rest
                .split(|c: char| c.is_whitespace() || c == '{' || c == '<')
                .any(|w| w == "for");
            if !trait_impl {
                for slot in block.iter_mut().skip(di + 1) {
                    let line = slot.as_str();
                    if !line.starts_with("    ") || line.starts_with("     ") {
                        continue;
                    }
                    let tail = &line[4..];
                    if has_pub(tail) || !fn_after_qualifiers(tail) {
                        continue;
                    }
                    let widened = widen_line(line);
                    *slot = widened;
                    n += 1;
                }
            }
        }
        "type" => {
            if !has_pub(&block[di]) {
                block[di] = widen_line(&block[di]);
                n += 1;
            }
            if keyword == "struct" {
                for slot in block.iter_mut().skip(di + 1) {
                    let line = slot.as_str();
                    if !line.starts_with("    ") || line.starts_with("     ") {
                        continue;
                    }
                    let tail = &line[4..];
                    if has_pub(tail) || !field_line(tail) {
                        continue;
                    }
                    let widened = widen_line(line);
                    *slot = widened;
                    n += 1;
                }
            }
        }
        _ => {
            if !has_pub(&block[di]) {
                block[di] = widen_line(&block[di]);
                n += 1;
            }
        }
    }
    Ok(n)
}

/// The keyword that declares a line, read off the text after an optional `pub`
/// and its scope and the qualifiers that only precede a declaration's own
/// keyword -- `async fn`, `unsafe fn` and `unsafe impl`, `default fn` -- or
/// `None` when the line declares nothing the walk knows. `const` is not a
/// qualifier: `const fn` stays `const`, and a `const` before a name is the
/// item itself.
fn decl_keyword(line: &str) -> Option<&'static str> {
    let mut t = line.trim_start();
    if let Some(rest) = t.strip_prefix("pub") {
        if let Some(r) = rest.strip_prefix('(') {
            let close = r.find(')')?;
            t = r[close + 1..].trim_start();
        } else if rest.starts_with(|c: char| c.is_whitespace()) {
            t = rest.trim_start();
        } else {
            return None;
        }
    }
    loop {
        let mut stripped = false;
        // A qualifier before the declaration keyword moves the keyword on,
        // which is what reads an `async fn` item as an `fn`. `const` is not
        // among them: `const fn` is the frame table's own shape, and its
        // keyword stays `const`.
        for q in ["async ", "unsafe ", "default "] {
            if let Some(rest) = t.strip_prefix(q) {
                t = rest.trim_start();
                stripped = true;
                break;
            }
        }
        if !stripped {
            break;
        }
    }
    for kw in [
        "fn",
        "struct",
        "enum",
        "union",
        "trait",
        "mod",
        "type",
        "impl",
        "const",
        "static",
        "macro_rules!",
    ] {
        if let Some(rest) = t.strip_prefix(kw) {
            let ok = rest.is_empty()
                || rest.starts_with(|c: char| c.is_whitespace())
                || rest.starts_with('(')
                || rest.starts_with('!')
                || rest.starts_with('<');
            if ok {
                return Some(kw);
            }
        }
    }
    None
}

/// Whether the item's own declaration line carries `keyword`.
fn decl_is(orig: &[&str], it: &Item, keyword: &str) -> bool {
    let stop = if it.brace_line > 0 {
        it.brace_line
    } else {
        it.end
    };
    for ln in it.start..=stop.min(orig.len().saturating_sub(1)) {
        if decl_keyword(orig[ln - 1]) == Some(keyword) {
            return true;
        }
    }
    false
}

/// Whether a top-level item is test code: its own header or attributes carry a
/// `cfg` that reads `test`. `#[cfg(not(test))]` is production code.
pub(crate) fn gated_test(orig: &[&str], it: &Item) -> bool {
    let stop = if it.brace_line > 0 {
        it.brace_line
    } else {
        it.end
    };
    for ln in it.start..=stop.min(orig.len().saturating_sub(1)) {
        let t = orig[ln - 1].trim_start();
        if let Some(rest) = t.strip_prefix("#[cfg(")
            && rest.contains("test")
            && !t.starts_with("#[cfg(not(")
        {
            return true;
        }
    }
    false
}

/// A line whose first token after the qualifiers is `fn`.
fn fn_after_qualifiers(t: &str) -> bool {
    let mut rest = t;
    loop {
        let mut matched = false;
        for q in ["default ", "unsafe ", "async ", "const "] {
            if let Some(r) = rest.strip_prefix(q) {
                rest = r.trim_start();
                matched = true;
                break;
            }
        }
        if !matched && let Some(r) = rest.strip_prefix("extern ") {
            rest = r.trim_start();
            if let Some(r) = rest.strip_prefix('"')
                && let Some(close) = r.find('"')
            {
                rest = r[close + 1..].trim_start();
            }
            matched = true;
        }
        if !matched {
            break;
        }
    }
    match rest.strip_prefix("fn") {
        Some(r) => r.is_empty() || r.starts_with(|c: char| c.is_whitespace()) || r.starts_with('<'),
        None => false,
    }
}

/// A field declaration line: a lowercase name, then a colon that is not `::`.
fn field_line(t: &str) -> bool {
    let mut chars = t.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if first != '_' && !first.is_ascii_lowercase() {
        return false;
    }
    let mut len = first.len_utf8();
    for c in chars.by_ref() {
        if c.is_alphanumeric() || c == '_' {
            len += c.len_utf8();
        } else {
            break;
        }
    }
    let after = t[len..].trim_start();
    after.starts_with(':') && !after.starts_with("::")
}

/// Whether a line's first token is a `pub`.
fn has_pub(t: &str) -> bool {
    let t = t.trim_start();
    t == "pub" || t.starts_with("pub ") || t.starts_with("pub(")
}

/// The line with `WIDEN` inserted after its indent.
fn widen_line(line: &str) -> String {
    let indent = line.len() - line.trim_start().len();
    format!("{}{}{}", &line[..indent], WIDEN, &line[indent..])
}

/// The neutralised code of a file, one entry per line.
pub(crate) fn neutralised_lines(text: &str) -> Result<Vec<String>, String> {
    let code = neutralise(text.as_bytes());
    String::from_utf8(code)
        .map(|text| text.split('\n').map(str::to_string).collect())
        .map_err(|_| "neutralised code is not valid UTF-8".to_string())
}

/// How many times a line names `name` as a path of its own: not as a field or
/// a method after a `.`, and not after a `::`, which is a variant or another
/// item's member.
pub(crate) fn count_refs(line: &str, name: &str) -> usize {
    let b = line.as_bytes();
    let nb = name.as_bytes();
    let mut count = 0usize;
    let mut from = 0usize;
    while let Some(rel) = find_at(b, from, nb) {
        let before_ok = rel == 0 || !is_word_byte(b[rel - 1]);
        let after = rel + nb.len();
        let after_ok = after >= b.len() || !is_word_byte(b[after]);
        let dotted = rel > 0
            && (b[rel - 1] == b'.' || (rel > 1 && b[rel - 1] == b':' && b[rel - 2] == b':'));
        if before_ok && after_ok && !dotted {
            count += 1;
        }
        from = rel + 1;
    }
    count
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neutralises_comments_and_literals() {
        let text = "fn f() { let s = \"a { b\"; /* c { */ let c = '{'; }";
        let code = String::from_utf8(neutralise(text.as_bytes())).unwrap();
        // Only fn's own braces survive; the comment's, the string's and the
        // char literal's are blanked.
        assert_eq!(code.matches('{').count(), 1);
        assert_eq!(code.matches('}').count(), 1);
        assert!(code.contains("let s ="));
        assert!(!code.contains("a { b"));
        // A lifetime is left in place.
        let text = "fn f<'a>(x: &'a str) -> &'a str {}";
        let code = String::from_utf8(neutralise(text.as_bytes())).unwrap();
        assert!(code.contains("'a"));
        // Block comments nest.
        let text = "fn g() { /* a /* b */ c */ { } }";
        let code = String::from_utf8(neutralise(text.as_bytes())).unwrap();
        assert_eq!(code.matches('{').count(), 2);
        assert_eq!(code.matches('}').count(), 2);
    }

    #[test]
    fn neutralises_raw_strings() {
        let text = r##"let s = r"a { b"; let t = r#"c { d"#; fn g() {}"##;
        let code = String::from_utf8(neutralise(text.as_bytes())).unwrap();
        assert_eq!(code.matches('{').count(), 1);
    }

    #[test]
    fn classifies_headers() {
        assert_eq!(classify_header("fn foo"), Some(("fn", "foo".to_string())));
        assert_eq!(
            classify_header("pub(crate) enum Request"),
            Some(("type", "Request".to_string()))
        );
        assert_eq!(
            classify_header("impl TerrainFrame"),
            Some(("impl", "TerrainFrame".to_string()))
        );
        // `const` is a qualifier here, not the item's keyword.
        assert_eq!(
            classify_header("const fn foo"),
            Some(("fn", "foo".to_string()))
        );
        assert_eq!(
            classify_header("mod tests"),
            Some(("mod", "tests".to_string()))
        );
        assert_eq!(
            classify_header("#[cfg(test)] mod tests"),
            Some(("mod", "tests".to_string()))
        );
        assert_eq!(
            classify_header("match request"),
            Some(("match", "request".to_string()))
        );
        assert_eq!(
            classify_header("pub struct Foo"),
            Some(("type", "Foo".to_string()))
        );
        // The `match` pattern searches the header, so a `match` that does
        // not start the statement is an item with the text after it.
        assert_eq!(
            classify_header("let media = match &request"),
            Some(("match", "&request".to_string()))
        );
        // A word that merely contains "match" is not one.
        assert_eq!(classify_header("matching = foo"), None);
        assert_eq!(classify_header(""), None);
        assert_eq!(classify_header("if x"), None);
        // An unclosed attribute fails the whole match, as the pattern does.
        assert_eq!(classify_header("#[foo bar fn baz"), None);
    }

    #[test]
    fn classifies_semi_statements() {
        // `const FOO` backtracks through the qualifier run: the run consumes
        // `const `, the keyword fails at `FOO`, and the boundary at 0 matches.
        assert_eq!(
            classify_semi("const FOO"),
            Some(("const", "FOO".to_string()))
        );
        assert_eq!(
            classify_semi("static mut BAR"),
            Some(("const", "BAR".to_string()))
        );
        assert_eq!(classify_semi("mod x"), Some(("mod", "x".to_string())));
        assert_eq!(
            classify_semi("type Alias = u8"),
            Some(("type", "Alias".to_string()))
        );
        assert_eq!(
            classify_semi("pub struct S"),
            Some(("type", "S".to_string()))
        );
        assert_eq!(classify_semi("use std::fmt"), None);
        assert_eq!(classify_semi("foo()"), None);
    }

    #[test]
    fn scan_attributes_lines_to_the_innermost_item() {
        let text = "//! doc\nuse std::x;\n\n/// Docs for foo\nfn foo() {\n    if true {\n        bar();\n    }\n}\n\nmod inner {\n    pub struct S;\n}\n";
        let sc = scan(text).unwrap();
        let mut kinds: Vec<(&str, &str, usize, usize)> = sc
            .items
            .iter()
            .map(|it| (it.kind, it.label.as_str(), it.start, it.end))
            .collect();
        kinds.sort();
        // `fn foo` starts at its doc line; the `if` body is not an item and
        // its line is owned by `foo`; `pub struct S;` is an item inside the
        // mod with no ancestor path, as the scan gives it.
        assert_eq!(
            kinds,
            vec![
                ("fn", "foo", 4, 9),
                ("mod", "inner", 11, 13),
                ("type", "S", 12, 12),
            ]
        );
        let foo = sc.items.iter().position(|it| it.label == "foo").unwrap();
        assert_eq!(sc.owner[7], Some(foo));
        assert_eq!(sc.owner[2], None);
        assert!(scan("fn f() {").is_err());
    }

    #[test]
    fn scans_the_frame_file() {
        let text =
            std::fs::read_to_string(repo_root().join("crates/ferroan-scene/src/frame.rs")).unwrap();
        let sc = scan(&text).unwrap();
        assert!(sc.items.len() > 100);
        // The two lists the sort check names are found here the same way.
        one_item(
            &sc,
            |it| it.kind == "type" && it.label == "Request",
            "frame",
            "enum Request",
        )
        .unwrap();
        one_item(
            &sc,
            |it| {
                it.kind == "match" && it.label == "request" && it.path.iter().any(|p| p == "answer")
            },
            "frame",
            "the `match request` in `fn answer`",
        )
        .unwrap();
    }

    #[test]
    fn the_shipped_central_lists_are_in_name_order() {
        // The record's standing commitment for the two lists that stay in
        // `frame.rs`: they hold in name order. This is the committed guard
        // on that order, and it runs in every `cargo test -p xtask` — the
        // gate's suite included — on the tree that ships, because no
        // behaviour witness can cover it: reordering an arm changes no
        // observable result, so the workspace suite stays green either way,
        // and a merge resolution that dropped the sort would ship unsorted.
        // It reads the shipped file and asserts nothing historical: the
        // merged image's entry sets are main's sets unedited, and that
        // half stays a report-block measurement (the record's merge
        // section says so, with the reason), while `verify-sort` re-proves
        // the sort's own commit and no later image.
        let text =
            std::fs::read_to_string(repo_root().join("crates/ferroan-scene/src/frame.rs")).unwrap();
        let sc = scan(&text).unwrap();
        let lines: Vec<String> = text.split('\n').map(str::to_string).collect();
        let enum_it = one_item(
            &sc,
            |it| it.kind == "type" && it.label == "Request",
            "shipped",
            "enum Request",
        )
        .unwrap();
        let match_it = one_item(
            &sc,
            |it| {
                it.kind == "match" && it.label == "request" && it.path.iter().any(|p| p == "answer")
            },
            "shipped",
            "the `match request` in `fn answer`",
        )
        .unwrap();
        let enum_entries = entries(&lines, enum_it.brace_line, enum_it.end, 4).unwrap();
        let match_entries = entries(&lines, match_it.brace_line, match_it.end, 8).unwrap();
        for (what, list) in [("enum", &enum_entries), ("match", &match_entries)] {
            // Non-empty first: an empty list would pass a sortedness check
            // vacuously, which is the guard proving nothing.
            assert!(!list.is_empty(), "the shipped {what} list is empty");
            let ns = names(list);
            let mut sorted = ns.clone();
            sorted.sort_unstable();
            assert_eq!(
                ns, sorted,
                "the shipped {what} list is not in name order; the \
                 record's move map keeps it that way and a merge resolution \
                 must land new entries into the order, not out of it"
            );
        }
    }

    #[test]
    fn entries_split_with_their_doc_lines_and_sort() {
        let lines: Vec<String> = [
            "pub(crate) enum Request {",
            "    /// Doc for B.",
            "    B {",
            "        reply: Sender<()>,",
            "    },",
            "    #[cfg(test)]",
            "    A {",
            "        reply: Sender<()>,",
            "    },",
            "}",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let es = entries(&lines, 1, 10, 4).unwrap();
        assert_eq!(names(&es), vec!["B", "A"]);
        // The doc line and the attribute travel with their entry.
        assert_eq!(
            es[0].block,
            vec![
                "    /// Doc for B.",
                "    B {",
                "        reply: Sender<()>,",
                "    },",
            ]
        );
        assert_eq!(
            es[1].block,
            vec![
                "    #[cfg(test)]",
                "    A {",
                "        reply: Sender<()>,",
                "    },",
            ]
        );
        let sorted = sorted_block(&es);
        // The sort is name order, and a permutation of the body's lines.
        assert_eq!(&sorted[..4], es[1].block);
        let mut want = lines[1..9].to_vec();
        want.sort();
        let mut got = sorted.clone();
        got.sort();
        assert_eq!(want, got);

        // A body paired with another entry's name changes the entries' texts
        // even though the line multiset cannot see it: this is the swap the
        // record's per-entry hashes exist to catch.
        let texts: Vec<String> = es.iter().map(|e| e.block.join("\n")).collect();
        let mut swapped = texts.clone();
        swapped.swap(0, 1);
        let mut lm_before: Vec<String> = texts
            .iter()
            .flat_map(|t| t.lines().map(str::to_string))
            .collect();
        lm_before.sort();
        let mut lm_after: Vec<String> = swapped
            .iter()
            .flat_map(|t| t.lines().map(str::to_string))
            .collect();
        lm_after.sort();
        assert_eq!(lm_before, lm_after);
        assert_ne!(texts, swapped);
    }

    #[test]
    fn entry_names_take_the_first_of_an_or_pattern() {
        assert_eq!(
            entry_name(
                "Request::SceneWaterHeight { reply } | Request::SceneTerrainHeight { reply, .. } => {"
            ),
            Some("Request::SceneWaterHeight".to_string())
        );
        assert_eq!(entry_name("AddNpc {").as_deref(), Some("AddNpc"));
        assert_eq!(
            entry_name("pub(crate) Foo::Bar").as_deref(),
            Some("Foo::Bar")
        );
        assert_eq!(entry_name("foo"), None);
        assert_eq!(entry_name("1Bad"), None);
    }

    #[test]
    fn entry_extraction_rejects_a_list_it_cannot_split() {
        // A non-entry line before the first entry is an error, as in the sort.
        let lines: Vec<String> = ["pub(crate) enum Request {", "    junk", "}"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert!(entries(&lines, 1, 3, 4).is_err());
        // Trailing lines with no entry after them are an error.
        let lines: Vec<String> = [
            "pub(crate) enum Request {",
            "    A {",
            "    },",
            "    // orphan comment",
            "}",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        assert!(entries(&lines, 1, 5, 4).is_err());
        // An entry that opens on a non-ASCII uppercase letter has no name the
        // patterns can read, and is refused rather than skipped.
        let lines: Vec<String> = ["pub(crate) enum Request {", "    Änfield {", "    }", "}"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert!(entries(&lines, 1, 4, 4).is_err());
    }

    #[test]
    fn hunk_headers_parse() {
        assert_eq!(
            hunk_starts(" -1211,7 +1211,7 @@ fn answer()"),
            Some((1211, 1211))
        );
        assert_eq!(hunk_starts(" -1 +1 @@ ..."), Some((1, 1)));
        assert_eq!(hunk_starts(" junk"), None);
        assert_eq!(hunk_starts(" -x +y @@"), None);
    }

    #[test]
    fn the_verify_commands_refuse_a_commit_that_is_not_theirs() {
        // Both constants are full shas, and different ones, so a typo cannot
        // pin a command to a commit that does not exist.
        assert_ne!(MOVE_COMMIT, SORT_COMMIT);
        for sha in [MOVE_COMMIT, SORT_COMMIT] {
            assert_eq!(sha.len(), 40, "{sha}");
            assert!(sha.chars().all(|c| c.is_ascii_hexdigit()), "{sha}");
        }
        // The pinned commit passes: no refusal text.
        assert_eq!(pin_refusal(MOVE_COMMIT, MOVE_COMMIT, MOVE_COMMIT), None);
        assert_eq!(pin_refusal(SORT_COMMIT, SORT_COMMIT, SORT_COMMIT), None);
        // A resolved commit that is not the pinned one is refused, and the
        // refusal names both the pinned commit and what was given.
        let text = pin_refusal(MOVE_COMMIT, SORT_COMMIT, SORT_COMMIT)
            .expect("verify-move refuses the sort commit");
        assert!(text.contains(MOVE_COMMIT), "{text}");
        assert!(text.contains(SORT_COMMIT), "{text}");
        let text = pin_refusal(SORT_COMMIT, "origin/main", "90c872efe")
            .expect("a branch tip that is not pinned is refused");
        assert!(text.contains("origin/main"), "{text}");
        assert!(text.contains("90c872efe"), "{text}");
    }

    #[test]
    fn the_json_report_creates_the_directory_it_writes_into() {
        // A clean checkout has no `.scratch/`, and the record's `--json`
        // path sits under one: the write creates the directory instead of
        // failing after the whole measurement.
        //
        // The guard removes the scratch directory on every path, including
        // a panicking assertion below, so a failed run leaves nothing behind
        // in the system temp root; the final line proves the success path's
        // cleanup rather than trusting the guard silently.
        let dir = std::env::temp_dir().join(format!("q795a-json-report-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        struct ScratchDir(std::path::PathBuf);
        impl Drop for ScratchDir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let guard = ScratchDir(dir.clone());
        let path = dir.join(".scratch").join("q795-measure.json");
        write_json_report(&path, "{}").expect("the report writes into a directory it creates");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{}");
        drop(guard);
        assert!(!dir.exists(), "the guard left the scratch directory behind");
    }

    // ------------------------------------------------------------------
    // the Q795b split
    // ------------------------------------------------------------------

    /// A fixture tree for `compute_split`: a root holding a small `frame.rs`,
    /// `frame/scene_open.rs` and one file under `frame/tests/`, which is the
    /// shape the command reads. The fixture is text for the scanner and not a
    /// crate that compiles — the command reads braces, comments and attributes
    /// and no more — so what these prove is the command's own arithmetic: what
    /// it locates, what it cuts, what it widens, what it binds and what it
    /// refuses. The real image is the one the record names.
    struct Fixture(std::path::PathBuf);

    impl Fixture {
        fn new(tag: &str) -> Fixture {
            let dir =
                std::env::temp_dir().join(format!("q795b-split-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            // `FRAME` is a repository-relative path, so the fixture's root is
            // the directory it joins onto and `src` is what it lands in.
            let frame = dir.join(FRAME);
            let src = frame.parent().expect("the fixture frame has a directory");
            std::fs::create_dir_all(src.join("frame").join("tests")).expect("the fixture tree");
            std::fs::write(&frame, FIXTURE_FRAME).expect("the fixture frame");
            std::fs::write(src.join("frame").join("scene_open.rs"), FIXTURE_OPEN)
                .expect("the fixture scene_open");
            std::fs::write(src.join("frame").join("tests").join("one.rs"), FIXTURE_TEST)
                .expect("the fixture test file");
            Fixture(dir)
        }

        fn root(&self) -> &Path {
            &self.0
        }

        fn read_frame(&self) -> String {
            std::fs::read_to_string(self.0.join(FRAME)).expect("the fixture frame")
        }

        fn write_frame(&self, text: &str) {
            std::fs::write(self.0.join(FRAME), text).expect("the fixture frame");
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// The command's refusal. `expect_err` would need `Plan: Debug`, and a test
    /// does not widen a production type to read one error string.
    fn refusal(plan: Result<Plan, String>) -> String {
        match plan {
            Ok(_) => panic!("the command was expected to refuse"),
            Err(text) => text,
        }
    }

    /// The fixture's `frame.rs`. It holds Q795a's declaration line, two kept
    /// functions and one gated one that read the moved names in the two ways a
    /// reader can, the eight `inbound` items and the six `run` items, and one
    /// type — `Scene` — no area names, which is what stays. `AttachmentList` is
    /// named by no kept line, no gated line and no `scene_open` line and by
    /// `fn run` alone, which is the shape that makes a child module bind a
    /// sibling itself. `apply` carries the `#[cfg(test)]` gate on its own line,
    /// which is the shape that proves an attribute moves with its item.
    const FIXTURE_FRAME: &str = r#"// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

mod scene_open;

fn kept_plain(post: Inbound) -> u64 {
    apply_inbound(post, 0)
}

#[cfg(test)]
fn kept_tests() -> u64 {
    apply(Inbound::Ping, 0) + tick(0)
}

/// The queue's posts.
enum Inbound {
    /// A ping.
    Ping,
}

/// One viewer's interest state.
struct Interest {
    busy: bool,
}

/// One presence's attachments.
struct AttachmentList {
    inner: u32,
}

impl AttachmentList {
    fn lock(&self) -> u32 {
        self.inner
    }
}

/// One presence's avatar.
struct Avatar {
    pose: u32,
}

#[cfg(test)]
fn apply(post: Inbound, count: u64) -> u64 {
    count
}

fn apply_inbound(post: Inbound, count: u64) -> u64 {
    count
}

impl Avatar {
    fn new() -> Self {
        Avatar { pose: 0 }
    }
}

fn next_tick(due: u64) -> u64 {
    due
}

fn sync_prim_bodies(count: u64) -> u64 {
    count
}

fn hand_to_physics(count: u64) -> u64 {
    count
}

fn run(scene: Scene, list: AttachmentList) -> u64 {
    tick(scene.frame_count)
}

fn tick(count: u64) -> u64 {
    count
}

fn may_wait_for(count: u64) -> u64 {
    count
}

struct Scene {
    frame_count: u64,
}
"#;

    /// What `scene_open.rs` holds: production code of the frame's subtree, so a
    /// name it reads is bound in `frame.rs` without a gate.
    const FIXTURE_OPEN: &str = r#"// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

use super::*;

fn open(scene: Scene) -> u64 {
    run(scene, 0)
}
"#;

    /// One of the test module's files, which reach `frame.rs`'s namespace
    /// through a glob and are test code for a binding's purpose.
    const FIXTURE_TEST: &str = r#"use super::*;

fn one() -> u32 {
    Avatar::new().pose
}
"#;

    #[test]
    fn the_split_moves_an_area_and_widens_what_it_moved() {
        let fx = Fixture::new("moves");
        let plan = compute_split(fx.root(), &["inbound", "run"], false).expect("the split");
        let frame = &plan.frame_out;
        // The declarations land after Q795a's, in one sorted run.
        assert!(frame.contains("mod scene_open;\n"), "{frame}");
        assert!(frame.contains("mod inbound;\nmod run;\n"), "{frame}");
        // The moved items are out of the frame's file.
        assert!(!frame.contains("enum Inbound {"), "{frame}");
        assert!(!frame.contains("fn apply_inbound("), "{frame}");
        assert!(!frame.contains("fn next_tick("), "{frame}");
        // What stays is what the file held besides them, and the cut takes the
        // blank line the run leaves behind with it.
        assert!(
            frame
                .contains("fn kept_plain(post: Inbound) -> u64 {\n    apply_inbound(post, 0)\n}\n"),
            "{frame}"
        );
        assert!(
            frame.contains("struct Scene {\n    frame_count: u64,\n}\n"),
            "{frame}"
        );

        let inbound = &plan.children[0].1;
        assert!(
            inbound.starts_with(
                "// Copyright (c) 2026 Ferroan contributors\n// SPDX-License-Identifier: MIT\n"
            ),
            "{inbound}"
        );
        // The module doc is the area's own, and the glob comes after the
        // siblings' uses, which is the order `cargo fmt` leaves.
        assert!(
            inbound.contains("//! The inbound queue and its application:"),
            "{inbound}"
        );
        assert!(
            inbound.contains("use super::*;\n\n/// The queue's posts.\npub(super) enum Inbound {"),
            "{inbound}"
        );
        // The doc comment and the gate move with their item, and so does the
        // `pub(super)` the move needs.
        assert!(
            inbound.contains("/// The queue's posts.\npub(super) enum Inbound {"),
            "{inbound}"
        );
        assert!(
            inbound
                .contains("#[cfg(test)]\npub(super) fn apply(post: Inbound, count: u64) -> u64 {"),
            "{inbound}"
        );
        assert!(
            inbound.contains("pub(super) struct AttachmentList {\n    pub(super) inner: u32,\n}"),
            "{inbound}"
        );
        assert!(
            inbound.contains("impl AttachmentList {\n    pub(super) fn lock(&self) -> u32 {"),
            "{inbound}"
        );
        assert!(
            inbound.contains("pub(super) fn apply_inbound("),
            "{inbound}"
        );
        // An enum's variants carry no visibility of their own, so they are not
        // widened, and a `pub` item keeps the one it had.
        assert!(inbound.contains("    /// A ping.\n    Ping,"), "{inbound}");

        let run = &plan.children[1].1;
        assert!(
            run.contains("pub(super) fn run(scene: Scene, list: AttachmentList) -> u64 {\n    tick(scene.frame_count)\n}"),
            "{run}"
        );
        // `run` names a sibling's item the frame binds only under `cfg(test)`,
        // which is not there in a production build, so the child binds it
        // itself, before the glob.
        assert!(
            run.contains("use super::inbound::AttachmentList;\nuse super::*;\n"),
            "{run}"
        );
        // The frame binds `Inbound`, `apply_inbound` and `run` plainly, so a
        // child needs no use for them; `AttachmentList` is the only sibling,
        // and the glob is the only other `use super::` the file holds.
        assert_eq!(run.matches("use super::inbound::").count(), 1, "{run}");
        assert_eq!(run.matches("use super::").count(), 2, "{run}");
    }

    #[test]
    fn the_split_binds_a_plain_name_and_gates_a_test_only_one() {
        let fx = Fixture::new("binds");
        let plan = compute_split(fx.root(), &["inbound", "run"], false).expect("the split");
        let frame = &plan.frame_out;
        // Read by kept production code, and by `scene_open.rs`: plain.
        assert!(frame.contains("use inbound::Inbound;\n"), "{frame}");
        assert!(frame.contains("use inbound::apply_inbound;\n"), "{frame}");
        assert!(frame.contains("use run::run;\n"), "{frame}");
        // Read by gated code and by the test module's file: gated, so a
        // non-test build sees no import and warns of none.
        assert!(
            frame.contains("#[cfg(test)]\nuse inbound::Avatar;\n"),
            "{frame}"
        );
        assert!(
            frame.contains("#[cfg(test)]\nuse inbound::apply;\n"),
            "{frame}"
        );
        assert!(frame.contains("#[cfg(test)]\nuse run::tick;\n"), "{frame}");
        // Named by no production, no gated and no test line: no binding at all.
        assert!(!frame.contains("Interest"), "{frame}");
        assert!(!frame.contains("may_wait_for"), "{frame}");
        assert!(!frame.contains("next_tick"), "{frame}");
        // `AttachmentList` is bound by the child, not by the frame.
        assert!(!frame.contains("AttachmentList"), "{frame}");
        // One `use` per line in path order, which is what `cargo fmt` leaves,
        // and every gated `use` in the file is one of these: a gate above a
        // `use` is a binding, and the fixture's own `#[cfg(test)] fn kept_tests`
        // is an attribute on an item that stays.
        let lines: Vec<&str> = frame.lines().collect();
        let mut uses: Vec<&str> = Vec::new();
        for (i, line) in lines.iter().enumerate() {
            if !line.starts_with("use ") {
                continue;
            }
            if i > 0 && lines[i - 1] == "#[cfg(test)]" {
                uses.push("#[cfg(test)]");
            }
            uses.push(line);
        }
        assert!(
            frame.contains("#[cfg(test)]\nfn kept_tests() -> u64 {"),
            "{frame}"
        );
        assert_eq!(
            uses,
            vec![
                "#[cfg(test)]",
                "use inbound::Avatar;",
                "use inbound::Inbound;",
                "#[cfg(test)]",
                "use inbound::apply;",
                "use inbound::apply_inbound;",
                "use run::run;",
                "#[cfg(test)]",
                "use run::tick;",
            ],
            "{frame}"
        );
    }

    #[test]
    fn the_split_reports_what_it_moved_and_what_it_bound() {
        let fx = Fixture::new("reports");
        let plan = compute_split(fx.root(), &["inbound", "run"], false).expect("the split");
        let text = plan.report.join("\n");
        assert!(text.contains("  inbound: 8 items, "), "{text}");
        assert!(text.contains("  run: 6 items, "), "{text}");
        assert!(
            text.contains("14 items, "),
            "every located item is counted once: {text}"
        );
        assert!(
            text.contains("6 frame bindings (3 gated), 1 sibling bindings"),
            "{text}"
        );
        assert!(text.contains("  binding: use inbound::Inbound;"), "{text}");
        assert!(
            text.contains("  binding (test only): use inbound::apply;"),
            "{text}"
        );
        assert!(
            text.contains("  sibling in run: use super::inbound::AttachmentList;"),
            "{text}"
        );
    }

    #[test]
    fn the_split_refuses_an_area_the_file_no_longer_holds() {
        let fx = Fixture::new("stale");
        // Take `enum Inbound` out, which is what a file that was already split
        // looks like to this area, and what a stale row in the table looks
        // like to any file.
        let text = fx.read_frame();
        let cut = text.replacen(
            "/// The queue's posts.\nenum Inbound {\n    /// A ping.\n    Ping,\n}\n\n",
            "",
            1,
        );
        assert_ne!(cut, text, "the fixture's enum is where the test expects it");
        fx.write_frame(&cut);
        let problem = refusal(compute_split(fx.root(), &["inbound"], false));
        assert!(
            problem.contains(
                "the `inbound` area names a top-level `type` `Inbound` this file does not hold"
            ),
            "{problem}"
        );
        assert!(
            problem.contains("`split --list` prints every top-level item"),
            "{problem}"
        );
        // One area's stale row does not block another's split, and the anchor
        // is still there: `run` is whole whatever happened to `inbound`.
        let plan = compute_split(fx.root(), &["run"], false)
            .expect("a run-only split is not blocked by another area");
        assert!(plan.frame_out.contains("mod run;\n"), "{}", plan.frame_out);
    }

    #[test]
    fn the_split_refuses_a_file_that_already_declares_the_module() {
        let fx = Fixture::new("declared");
        let before = fx.read_frame();
        let text = before.replacen("mod scene_open;\n", "mod scene_open;\nmod inbound;\n", 1);
        assert_ne!(
            text, before,
            "the fixture's anchor is where the test expects it"
        );
        fx.write_frame(&text);
        let problem = refusal(compute_split(fx.root(), &["inbound"], false));
        assert!(
            problem.contains("already declares `mod inbound;`"),
            "{problem}"
        );
        assert!(
            problem.contains("regenerates the child modules from an unsplit base"),
            "{problem}"
        );
        assert!(
            problem.contains("restore the `frame.rs` from before the declarations landed"),
            "{problem}"
        );
        assert!(
            !problem.contains("take origin/main's"),
            "the refusal must not name the recovery a landed main cannot run: {problem}"
        );
        // Only the asked-for area is checked, so a file that already declares a
        // *different* area's module still splits: that is how an area is added
        // one at a time, and the refusal names the whole-file command for the
        // shape that would leave an earlier block behind.
        let plan = compute_split(fx.root(), &["run"], false)
            .expect("another area's declaration does not block this one");
        assert_eq!(
            plan.frame_out.matches("mod inbound;").count(),
            1,
            "{}",
            plan.frame_out
        );
        assert_eq!(
            plan.frame_out.matches("mod run;").count(),
            1,
            "{}",
            plan.frame_out
        );
    }

    #[test]
    fn the_workspace_edition_is_read_from_the_root_manifest() {
        let dir = std::env::temp_dir().join(format!("q795b-edition-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("the fixture dir");
        // The table is not the first one, and a commented-out edition and an
        // `edition2`-shaped key sit before the real line, which the scan must
        // skip rather than mistake for it.
        std::fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname = \"other\"\n\n[workspace.package]\nversion = \"0.1.0\"\n#edition = \"1999\"\nedition2 = \"x\"\nedition = \"2024\"\nlicense = \"MIT\"\n",
        )
        .expect("the fixture manifest");
        assert_eq!(
            workspace_edition(&dir).expect("the edition"),
            "2024",
            "the scan reads the workspace edition and skips the lookalikes"
        );
        std::fs::write(
            dir.join("Cargo.toml"),
            "[workspace.package]\nedition = \"2021\"\n",
        )
        .expect("the fixture manifest");
        assert_eq!(
            workspace_edition(&dir).expect("the edition"),
            "2021",
            "the scan reads the table wherever it sits"
        );
        std::fs::write(dir.join("Cargo.toml"), "[package]\nname = \"x\"\n")
            .expect("the fixture manifest");
        let problem = match workspace_edition(&dir) {
            Ok(_) => panic!("a manifest without the table is refused"),
            Err(text) => text,
        };
        assert!(problem.contains("[workspace.package]"), "{problem}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_restore_puts_every_file_back_as_the_run_found_it() {
        let dir = std::env::temp_dir().join(format!("q795b-restore-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let frame_dir = dir.join("crates").join("ferroan-scene").join("src");
        std::fs::create_dir_all(frame_dir.join("frame")).expect("the fixture tree");
        let frame = frame_dir.join("frame.rs");
        std::fs::write(&frame, "the original frame\n").expect("the fixture frame");
        std::fs::write(
            frame_dir.join("frame").join("inbound.rs"),
            "the stale child\n",
        )
        .expect("the fixture child");
        // The run overwrote both and created one the tree did not hold.
        std::fs::write(&frame, "the split frame\n").expect("the fixture frame");
        std::fs::write(frame_dir.join("frame").join("run.rs"), "the new child\n")
            .expect("the fixture child");
        let children = [
            (
                "crates/ferroan-scene/src/frame/inbound.rs",
                Some("the stale child\n".to_string()),
            ),
            ("crates/ferroan-scene/src/frame/run.rs", None),
            // A child the run never created and the tree never held: the
            // restore has nothing to remove, and its absence is not a failure.
            ("crates/ferroan-scene/src/frame/scene_state.rs", None),
        ];
        let failures = restore_tree(&dir, &frame, "the original frame\n", &children);
        assert!(failures.is_empty(), "{failures:?}");
        assert_eq!(
            std::fs::read_to_string(&frame).expect("the fixture frame"),
            "the original frame\n",
            "the frame is back as the run found it"
        );
        assert_eq!(
            std::fs::read_to_string(frame_dir.join("frame").join("inbound.rs"))
                .expect("the fixture child"),
            "the stale child\n",
            "the stale child is back as the run found it"
        );
        assert!(
            !frame_dir.join("frame").join("run.rs").exists(),
            "the child the run created is removed again"
        );
        assert!(
            !frame_dir.join("frame").join("scene_state.rs").exists(),
            "the child the run never created is untouched"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_failed_formatter_puts_the_tree_back_through_the_write_path() {
        // The restore's wiring is one shared path: every failure after the
        // pre-run images -- a write that failed, a formatter that exited
        // badly or could not run -- folds into the one `fail_restored` call
        // inside `write_and_format`. This drives that path end to end, which
        // the helper-level restore test cannot: the plan is written over a
        // stale child and an absent one, the formatter cannot run, and every
        // file the run wrote is back exactly as the run found it. A
        // formatter that is missing is the failure every platform can force
        // without a script, so the test runs the same everywhere.
        let fx = Fixture::new("fmt-fail");
        let plan = compute_split(fx.root(), &["inbound", "run"], false).expect("the split");
        // A stale child for one of the plan's children, so the restore's
        // overwrite-back branch is exercised beside the remove branch; the
        // other child the tree does not hold comes back as absent.
        let stale_path = fx.root().join(plan.children[0].0);
        std::fs::write(&stale_path, "the stale child\n").expect("the stale child");
        let frame = fx.root().join(FRAME);
        let original_frame = std::fs::read_to_string(&frame).expect("the fixture frame");
        let mut original_children: Vec<(&'static str, Option<String>)> = Vec::new();
        for &(path, _) in &plan.children {
            let target = fx.root().join(path);
            match std::fs::read_to_string(&target) {
                Ok(text) => original_children.push((path, Some(text))),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    original_children.push((path, None))
                }
                Err(error) => {
                    panic!(
                        "cannot read {} for the restore image: {error}",
                        target.display()
                    )
                }
            }
        }
        assert!(
            original_children.iter().any(|(_, before)| before.is_some())
                && original_children.iter().any(|(_, before)| before.is_none()),
            "the fixture holds one stale child and one absent: {original_children:?}"
        );
        let missing = fx.root().join("no-such-formatter");
        let code = write_and_format(
            fx.root(),
            &frame,
            &plan,
            &original_frame,
            &original_children,
            "2021",
            &missing,
        );
        assert_eq!(
            code,
            ExitCode::FAILURE,
            "the formatter failure fails the run"
        );
        assert_eq!(
            std::fs::read_to_string(&frame).expect("the frame"),
            original_frame,
            "the frame is back as the run found it"
        );
        for (path, before) in &original_children {
            let target = fx.root().join(path);
            match before {
                Some(text) => assert_eq!(
                    std::fs::read_to_string(&target).expect("the child"),
                    *text,
                    "{path} is back as the run found it"
                ),
                None => assert!(
                    !target.exists(),
                    "the child the run created is removed again: {path}"
                ),
            }
        }
    }

    #[test]
    fn the_run_warns_on_a_relative_path_the_move_carries_deeper() {
        // The fixture frame with a doc link written for `src/frame.rs`'s own
        // depth inside one of the moved items. The move copies the item
        // verbatim, and the path the child module needs is one `../` level
        // deeper, so the run cannot fix it and must name it.
        let fx = Fixture::new("warn");
        let frame = FIXTURE_FRAME.replace(
            "/// The queue's posts.\nenum Inbound {",
            "/// The queue's posts, as [docs/found/Q608.md]: \
             ../../../docs/found/Q608.md records.\nenum Inbound {",
        );
        assert_ne!(frame, FIXTURE_FRAME, "the anchor is the fixture's own");
        fx.write_frame(&frame);
        let plan = compute_split(fx.root(), &["inbound", "run"], false).expect("the split");
        let joined = plan.warnings.join("\n");
        assert!(
            joined.contains("Inbound") && joined.contains("../../../docs/found/Q608.md"),
            "the warning names the item and the path it carries: {joined}"
        );
        // The control: the same fixture without the relative path warns of
        // nothing, so what fired was the path and not the run.
        let control = Fixture::new("warn-control");
        let plain =
            compute_split(control.root(), &["inbound", "run"], false).expect("the control split");
        assert!(plain.warnings.is_empty(), "{:?}", plain.warnings);
    }

    #[test]
    fn the_split_lists_the_top_level_items_it_names() {
        let fx = Fixture::new("lists");
        let plan = compute_split(fx.root(), &["inbound"], true).expect("the list");
        let text = plan.report.join("\n");
        assert!(
            text.starts_with("the 18 top-level items of crates/ferroan-scene/src/frame.rs:"),
            "{text}"
        );
        assert_eq!(text.lines().count(), 19, "{text}");
        assert!(text.contains("type   Inbound ("), "{text}");
        assert!(text.contains("type   Scene ("), "{text}");
        assert!(text.contains("type   AttachmentList ("), "{text}");
        assert!(text.contains("impl   AttachmentList ("), "{text}");
        assert!(text.contains("fn     run ("), "{text}");
        assert!(text.contains("mod    scene_open ("), "{text}");
        // A listing reads and writes nothing.
        assert!(plan.frame_out.is_empty());
        assert!(plan.children.is_empty());
        assert_eq!(
            fx.read_frame(),
            FIXTURE_FRAME,
            "a listing leaves the file alone"
        );
    }

    #[test]
    fn a_moved_item_is_proven_to_differ_by_the_inserted_prefix_only() {
        // A file's lines plus the empty one a trailing newline leaves, which is
        // what `split('\n')` gives and what `moved_and_widened` bounds against.
        let orig: Vec<&str> = vec![
            "/// The scene.",
            "struct Scene {",
            "    frame_count: u64,",
            "}",
            "",
        ];
        let p = Placed {
            area: 0,
            kind: "type",
            label: "Scene".to_string(),
            start: 2,
            end: 4,
        };
        let (block, n, ok) = moved_and_widened(&orig, &p).expect("the move");
        // The doc comment is not the item's first line here, so the cut starts
        // at the declaration and the comment stays in the frame's file.
        assert_eq!(n, 2, "{block:?}");
        assert_eq!(
            block,
            vec![
                "pub(super) struct Scene {".to_string(),
                "    pub(super) frame_count: u64,".to_string(),
                "}".to_string()
            ]
        );
        // The flag is a proof and not a check that can fail on this code: every
        // line `widen_block` changes is the original with `WIDEN` inserted, so
        // a move that edited a body could not pass it. It is here so a future
        // `widen_block` that rewrites text is refused rather than written.
        assert!(ok, "{block:?}");

        // An item that runs past the file is refused.
        let past = Placed {
            area: 0,
            kind: "type",
            label: "Scene".to_string(),
            start: 3,
            end: 9,
        };
        assert!(moved_and_widened(&orig, &past).is_err());
        // An item with no declaration line is refused.
        let bare: Vec<&str> = vec!["    body()", "}", ""];
        let nop = Placed {
            area: 0,
            kind: "fn",
            label: "body".to_string(),
            start: 1,
            end: 2,
        };
        assert!(moved_and_widened(&bare, &nop).is_err());
    }

    #[test]
    fn widening_inserts_the_prefix_and_touches_nothing_else() {
        // A struct: the declaration and every private field.
        let mut block: Vec<String> = [
            "struct Scene {",
            "    /// A field.",
            "    frame_count: u64,",
            "    pub already: u64,",
            "    const_like: u64,",
            "}",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let n = widen_block(&mut block, "type").expect("the struct widens");
        assert_eq!(n, 3, "{block:?}");
        assert_eq!(block[0], "pub(super) struct Scene {");
        assert_eq!(block[1], "    /// A field.");
        assert_eq!(block[2], "    pub(super) frame_count: u64,");
        assert_eq!(block[3], "    pub already: u64,");
        assert_eq!(block[4], "    pub(super) const_like: u64,");

        // An enum: its variants carry no visibility of their own.
        let mut block: Vec<String> = ["enum Inbound {", "    /// A ping.", "    Ping,", "}"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let n = widen_block(&mut block, "type").expect("the enum widens");
        assert_eq!(n, 1, "{block:?}");
        assert_eq!(block[0], "pub(super) enum Inbound {");
        assert_eq!(block[2], "    Ping,");

        // An inherent impl widens its methods.
        let mut block: Vec<String> = [
            "impl Avatar {",
            "    /// A constructor.",
            "    fn new() -> Self {",
            "        Avatar",
            "    }",
            "}",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let n = widen_block(&mut block, "impl").expect("the impl widens");
        assert_eq!(n, 1, "{block:?}");
        assert_eq!(block[0], "impl Avatar {");
        assert_eq!(block[1], "    /// A constructor.");
        assert_eq!(block[2], "    pub(super) fn new() -> Self {");

        // A trait impl keeps the trait's own visibility on its methods.
        let mut block: Vec<String> = ["impl Drop for Avatar {", "    fn drop(&mut self) {}", "}"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let n = widen_block(&mut block, "impl").expect("the trait impl widens nothing");
        assert_eq!(n, 0, "{block:?}");
        assert_eq!(block[1], "    fn drop(&mut self) {}");

        // A free function, a constant and a gated one.
        let mut block = ["fn run(scene: Scene) -> u64 { 0 }"]
            .iter()
            .map(|s| s.to_string())
            .collect::<Vec<_>>();
        widen_block(&mut block, "fn").expect("the fn widens");
        assert_eq!(block[0], "pub(super) fn run(scene: Scene) -> u64 { 0 }");
        let mut block = ["const NO_RUNTIME_MARK: u32 = 1;"]
            .iter()
            .map(|s| s.to_string())
            .collect::<Vec<_>>();
        widen_block(&mut block, "const").expect("the const widens");
        assert_eq!(block[0], "pub(super) const NO_RUNTIME_MARK: u32 = 1;");
        let mut block = ["pub(crate) fn kept() {}"]
            .iter()
            .map(|s| s.to_string())
            .collect::<Vec<_>>();
        let n = widen_block(&mut block, "fn").expect("a pub item keeps its pub");
        assert_eq!(n, 0, "{block:?}");
        assert_eq!(block[0], "pub(crate) fn kept() {}");

        // An item with no declaration line is refused rather than widened.
        let mut block = ["    body()", "}"]
            .iter()
            .map(|s| s.to_string())
            .collect::<Vec<_>>();
        assert!(widen_block(&mut block, "fn").is_err());
    }

    #[test]
    fn the_widened_line_is_the_original_with_the_prefix_inserted() {
        for line in [
            "struct Scene {",
            "    frame_count: u64,",
            "        deep: u64,",
            "fn run(scene: Scene) -> u64 {",
            "\t fn tabbed() {}",
        ] {
            let widened = widen_line(line);
            let indent = line.len() - line.trim_start().len();
            assert_eq!(
                widened,
                format!("{}{WIDEN}{}", &line[..indent], &line[indent..]),
                "{widened}"
            );
            // The invariant `moved_and_widened` refuses a move on: strip the
            // prefix once and the child's line is the file's own.
            assert_eq!(widened.replacen(WIDEN, "", 1), line, "{widened}");
            assert_eq!(
                widened,
                widen_line(&widened.replacen(WIDEN, "", 1)),
                "{widened}"
            );
        }
        // What `widen_block` skips is what `has_pub` reads.
        assert!(!has_pub("    frame_count: u64,"));
        assert!(has_pub("    pub frame_count: u64,"));
        assert!(has_pub("    pub(crate) frame_count: u64,"));
        assert!(has_pub("pub"));
        assert!(!has_pub("puberty: u32,"));
    }

    #[test]
    fn a_reference_is_a_path_of_its_own() {
        // A field or a method after a `.`, and a member after a `::`, are
        // another item's, not a path to the moved name.
        assert_eq!(count_refs("let x = write.apply(&mut scene);", "apply"), 0);
        assert_eq!(count_refs("Request::Interest { settings }", "Interest"), 0);
        assert_eq!(count_refs("crate::frame::Scene::default()", "Scene"), 0);
        assert_eq!(count_refs("scene: &mut Scene,", "Scene"), 1);
        assert_eq!(count_refs("Avatar::new(agent, pose),", "Avatar"), 1);
        assert_eq!(count_refs("Interest { busy: false }", "Interest"), 1);
        // A word boundary: a longer name that starts or ends with it is not a
        // hit, which is what keeps `apply` from counting `apply_inbound`.
        assert_eq!(count_refs("InterestGate { busy }", "Interest"), 0);
        assert_eq!(count_refs("my_apply(x)", "apply"), 0);
        assert_eq!(count_refs("apply_inbound(post, 0)", "apply"), 0);
        assert_eq!(count_refs("apply(x) + apply(y)", "apply"), 2);
    }

    #[test]
    fn the_declaration_keywords_and_field_shapes_are_read_off_the_text() {
        assert_eq!(decl_keyword("struct Scene {"), Some("struct"));
        assert_eq!(decl_keyword("pub(crate) enum Request {"), Some("enum"));
        assert_eq!(decl_keyword("pub fn kept() {}"), Some("fn"));
        assert_eq!(decl_keyword("pub const fn both() {}"), Some("const"));
        assert_eq!(decl_keyword("    fn inner() {}"), Some("fn"));
        assert_eq!(decl_keyword("impl Drop for Avatar {"), Some("impl"));
        assert_eq!(decl_keyword("macro_rules! make {"), Some("macro_rules!"));
        assert_eq!(decl_keyword("static COUNT: u32 = 1;"), Some("static"));
        assert_eq!(decl_keyword("type Alias = u64;"), Some("type"));
        // A qualifier before the declaration keyword moves the keyword on,
        // which is how the region tool reads `async fn serve` as an `fn`;
        // `const` is not a qualifier and keeps its own keyword.
        assert_eq!(decl_keyword("async fn pump() {}"), Some("fn"));
        assert_eq!(decl_keyword("pub async fn pump() {}"), Some("fn"));
        assert_eq!(
            decl_keyword("async unsafe fn both_qualifiers() {}"),
            Some("fn")
        );
        assert_eq!(decl_keyword("unsafe fn raw() {}"), Some("fn"));
        assert_eq!(
            decl_keyword("unsafe impl Marker for Scene {}"),
            Some("impl")
        );
        assert_eq!(decl_keyword("default fn fallback() {}"), Some("fn"));
        assert_eq!(decl_keyword("pub(crate) const fn keep() {}"), Some("const"));
        // An attribute, a comment and a longer word that starts with a keyword
        // declare nothing.
        assert_eq!(decl_keyword("#[cfg(test)]"), None);
        assert_eq!(decl_keyword("/// A doc comment."), None);
        assert_eq!(decl_keyword("constANT: u32 = 1;"), None);
        assert_eq!(decl_keyword("puberty: u32,"), None);
        assert_eq!(decl_keyword("function_like: u32,"), None);

        // A field: a lowercase or underscore name, then a colon that is not
        // `::`, and not a `const` declaration.
        assert!(field_line("frame_count: u64,"));
        assert!(field_line("_hold: Option<u32>,"));
        assert!(field_line("x: u64,"));
        assert!(!field_line("a::b"));
        assert!(!field_line("Frame: u64,"));
        assert!(!field_line("fn lock(&self) {"));
        assert!(!field_line("::colon"));
        assert!(!field_line("const FOO: u32 = 1;"));
        assert!(!field_line(""));

        // The qualifiers an impl's method can carry before its `fn`.
        assert!(fn_after_qualifiers("fn run() {}"));
        assert!(fn_after_qualifiers("fn<'a>() {}"));
        assert!(fn_after_qualifiers("async fn run() {}"));
        assert!(fn_after_qualifiers("const fn run() {}"));
        assert!(fn_after_qualifiers("unsafe fn run() {}"));
        assert!(fn_after_qualifiers("default fn run() {}"));
        assert!(fn_after_qualifiers("extern \"C\" fn run() {}"));
        assert!(fn_after_qualifiers("async unsafe fn run() {}"));
        assert!(!fn_after_qualifiers("pub(super) fn run() {}"));
        assert!(!fn_after_qualifiers("function_like: u32,"));
        assert!(!fn_after_qualifiers(""));
    }
}

// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! `cargo xtask fold-entries` (D-Q797) writes the one-file-per-entry
//! folders back into the three documents that carry generated sections,
//! between `<!-- ferroan-fold:begin <region> -->` and
//! `<!-- ferroan-fold:end <region> -->` marker lines. Q790 moved the
//! shared lists into entry folders and left those three documents holding
//! the prose items append to, so item pull requests kept editing them and
//! kept conflicting with each other; `cargo xtask docs <list>` prints a
//! folder for reading and writes nothing, which is why this is a second
//! task and not a list of the first.
//!
//! A region's text is its folder's `.md` entry files in name order, each
//! file's text with its trailing blank lines trimmed, joined by the
//! region's own join. The order is therefore deterministic and stable:
//! an entry file name carries a three-digit prefix, so a folder's sorted
//! order is the order the document reads in, and an item appends its own
//! file at the end without touching another's.
//!
//! Without `--check` the documents are rewritten in place; the project
//! manager runs that once a day as one documentation-only pull request.
//! With `--check` nothing is written and a stale section fails the run,
//! naming the document. An item pull request that adds entry files only
//! never runs the check: `cargo xtask ci scope` reports `folded=false`
//! for a diff that touches none of the three documents and not this file.
//! The scope command turns the check on for this file as well as the three
//! documents, the producer alongside the products: a change to the joins,
//! the ordering, the re-relativisation or the refusals here can stale
//! every section at once while the diff touches none of them, and the
//! check has to run on the pull request that makes it, not on the post-
//! merge run after the documents have been silently rewritten.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// The marker that opens a generated region.
pub(crate) const BEGIN: &str = "<!-- ferroan-fold:begin ";
/// The marker that closes a generated region.
pub(crate) const END: &str = "<!-- ferroan-fold:end ";
/// What closes a marker.
const MARKER_END: &str = " -->";

/// How a region's entries are put together into its text.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Join {
    /// One entry per line with no blank line between: a table's rows.
    Lines,
    /// One blank line between entries: paragraphs.
    Paragraphs,
    /// A comma-separated list with `and` before the last entry: the
    /// script oracle's recording-set names.
    NameList,
}

/// One generated region of one document.
pub(crate) struct Region {
    /// The marker's region name.
    pub name: &'static str,
    /// The folder holding this region's entry files, relative to the
    /// document's entry root. `.` reads the root itself.
    pub folder: &'static str,
    /// How the entries are joined.
    pub join: Join,
    /// The text before the entries. `{count}` is the entry count in
    /// words.
    pub before: &'static str,
    /// The text after the entries.
    pub after: &'static str,
}

/// One document with generated regions.
pub(crate) struct Doc {
    /// The name `--doc` takes.
    pub name: &'static str,
    /// The document's path, relative to the repository root.
    pub path: &'static str,
    /// The folder holding this document's entry roots, relative to the
    /// repository root.
    pub root: &'static str,
    /// The document's regions, in the order they appear in the file.
    pub regions: &'static [Region],
}

/// The three documents Q797 folds, in the order the usage names them.
pub(crate) const DOCS: &[Doc] = &[
    Doc {
        name: "architecture",
        path: "ARCHITECTURE.md",
        root: "docs/architecture/entries",
        regions: &[Region {
            name: "implemented",
            folder: "implemented",
            // The table's header and separator are stable, so they are
            // the region's own before-text and never an entry: an item
            // adds a row, not a column.
            join: Join::Lines,
            before: "| Crate | Purpose | Phase | Status |\n| --- | --- | --- | --- |\n",
            after: "",
        }],
    },
    Doc {
        name: "testing",
        path: "docs/TESTING.md",
        root: "docs/testing/entries",
        regions: &[
            Region {
                name: "live-harness",
                folder: "live-harness",
                join: Join::Paragraphs,
                before: "",
                after: "",
            },
            Region {
                name: "memory",
                folder: "memory",
                join: Join::Paragraphs,
                before: "",
                after: "",
            },
            Region {
                name: "evidence",
                folder: "evidence",
                join: Join::Paragraphs,
                before: "",
                after: "",
            },
            Region {
                name: "containers",
                folder: "containers",
                join: Join::Paragraphs,
                before: "",
                after: "",
            },
            Region {
                name: "honest-status",
                folder: "honest-status",
                join: Join::Paragraphs,
                before: "",
                after: "",
            },
        ],
    },
    Doc {
        name: "script-oracle",
        path: "tools/script-oracle/README.md",
        root: "tools/script-oracle/naming",
        regions: &[Region {
            name: "recording-sets",
            folder: ".",
            // The sentence that names the phases is stable prose and the
            // count is the entry count, so both belong to the region
            // rather than to an entry: a new set moves the count without
            // editing a shared line.
            join: Join::NameList,
            before: "The recordings for P4.5 through P4.13d, P4.20, P4.21 and P4.23 (P4.19a through P4.19o) add their own sets to this tool, each in its own file under `Sets/`. Every set the tool writes is named here, {count} in all: ",
            after: ".",
        }],
    },
];

/// `cargo xtask fold-entries [--check] [--doc <name>]`.
pub(crate) fn run(args: &[&str]) -> ExitCode {
    let mut check = false;
    let mut only: Option<&str> = None;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match *arg {
            "--check" => check = true,
            "--doc" => match rest.next() {
                Some(name) => only = Some(*name),
                None => {
                    eprintln!("fold-entries: --doc needs a document name");
                    return ExitCode::from(2);
                }
            },
            other => {
                eprintln!("fold-entries: unexpected argument `{other}`");
                return ExitCode::from(2);
            }
        }
    }
    let root = crate::repo_root();
    let docs: Vec<&Doc> = match only {
        None => DOCS.iter().collect(),
        Some(name) => {
            let Some(doc) = DOCS.iter().find(|doc| doc.name == name) else {
                eprintln!(
                    "fold-entries: unknown document `{name}`; the documents are: {}",
                    names()
                );
                return ExitCode::from(2);
            };
            vec![doc]
        }
    };
    if check {
        return match stale(&root, &docs) {
            Err(problem) => {
                eprintln!("fold-entries: {problem}");
                ExitCode::FAILURE
            }
            Ok(fresh) if fresh.is_empty() => {
                println!(
                    "fold-entries: the generated sections of {} document(s) are up to date.",
                    docs.len()
                );
                ExitCode::SUCCESS
            }
            Ok(stale) => {
                for line in &stale {
                    eprintln!("fold-entries: {line}");
                }
                eprintln!(
                    "fold-entries: run `cargo xtask fold-entries` to write the entries back; \
                     the project manager runs it once a day as one documentation-only pull \
                     request."
                );
                ExitCode::FAILURE
            }
        };
    }
    match write(&root, &docs) {
        Err(problem) => {
            eprintln!("fold-entries: {problem}");
            ExitCode::FAILURE
        }
        Ok(changed) => {
            if changed.is_empty() {
                println!(
                    "fold-entries: {} document(s) already held their entries folded.",
                    docs.len()
                );
            } else {
                for line in &changed {
                    println!("fold-entries: wrote {line}");
                }
            }
            ExitCode::SUCCESS
        }
    }
}

/// The document names, for the usage line and the error messages.
pub(crate) fn names() -> String {
    DOCS.iter()
        .map(|doc| doc.name)
        .collect::<Vec<_>>()
        .join(", ")
}

/// Every document whose generated section is not what its entries fold
/// to, named by its path.
pub(crate) fn stale(root: &Path, docs: &[&Doc]) -> Result<Vec<String>, String> {
    let mut stale = Vec::new();
    for doc in docs {
        let text = read(&root.join(doc.path))?;
        if fold(root, doc)? != text {
            stale.push(format!(
                "{}: the generated section is out of date",
                doc.path
            ));
        }
    }
    Ok(stale)
}

/// Write every document that is out of date and return the ones written.
pub(crate) fn write(root: &Path, docs: &[&Doc]) -> Result<Vec<String>, String> {
    let mut changed = Vec::new();
    for doc in docs {
        let path = root.join(doc.path);
        let before = read(&path)?;
        let after = fold(root, doc)?;
        if after != before {
            fs::write(&path, &after)
                .map_err(|error| format!("could not write {}: {error}", path.display()))?;
            changed.push(doc.path.to_owned());
        }
    }
    Ok(changed)
}

/// One document's text with every region replaced by its entries. The
/// markers themselves stay, each on its own line.
pub(crate) fn fold(root: &Path, doc: &Doc) -> Result<String, String> {
    let text = read(&root.join(doc.path))?;
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0usize;
    for region in doc.regions {
        let (body_start, end_line_start) =
            markers(&text, region.name).map_err(|error| format!("{}: {error}", doc.path))?;
        if body_start < cursor {
            return Err(format!(
                "the `{}` region's markers are out of order in {}",
                region.name, doc.path
            ));
        }
        out.push_str(&text[cursor..body_start]);
        out.push_str(&region_text(root, doc, region)?);
        out.push('\n');
        cursor = end_line_start;
    }
    out.push_str(&text[cursor..]);
    Ok(out)
}

/// The range of one region: the offset just past its begin marker's line,
/// and the offset where its end marker's line starts. The pair must appear
/// exactly once: a document carrying it twice — a merge resolution that
/// kept both sides, the very duplication this task removes from
/// docs/TESTING.md — would fold to itself with the second copy frozen, so
/// `--check` would report the section up to date forever. Refuse instead.
fn markers(text: &str, name: &str) -> Result<(usize, usize), String> {
    let open = format!("{BEGIN}{name}{MARKER_END}");
    let close = format!("{END}{name}{MARKER_END}");
    let begins = marker_line_count(text, &open);
    let ends = marker_line_count(text, &close);
    if begins > 1 || ends > 1 {
        return Err(format!(
            "the `{name}` region holds {begins} `{open}` and {ends} `{close}` marker lines, and a document carries a region's pair exactly once"
        ));
    }
    let begin = line_start_of(text, &open)
        .ok_or_else(|| format!("{} holds no `{open}` marker line", name))?;
    let body_start = next_line_start(text, begin + open.len());
    let end = line_start_of(&text[body_start..], &close)
        .map(|found| body_start + found)
        .ok_or_else(|| format!("{} holds no `{close}` marker line", name))?;
    Ok((body_start, end))
}

/// The number of lines of `text` that start with `marker`, the scan
/// `line_start_of` reads: a marker mentioned mid-line or inside another
/// region's text does not count.
fn marker_line_count(text: &str, marker: &str) -> usize {
    let mut count = 0;
    let mut at = 0usize;
    loop {
        match text[at..].find('\n') {
            Some(offset) => {
                count += usize::from(text[at..at + offset].starts_with(marker));
                at += offset + 1;
            }
            None => {
                count += usize::from(text[at..].starts_with(marker));
                break;
            }
        }
    }
    count
}

/// The offset of the line after the one at or past `from`.
fn next_line_start(text: &str, from: usize) -> usize {
    match text[from..].find('\n') {
        Some(offset) => from + offset + 1,
        None => text.len(),
    }
}

/// The offset of a line that starts with `marker`, or `None`.
fn line_start_of(text: &str, marker: &str) -> Option<usize> {
    if text.starts_with(marker) {
        return Some(0);
    }
    let mut at = 0usize;
    while let Some(offset) = text[at..].find('\n').map(|found| at + found + 1) {
        if text[offset..].starts_with(marker) {
            return Some(offset);
        }
        at = offset;
    }
    None
}

/// A region's folded text, with no trailing newline: `fold` adds the one
/// that ends the line before the closing marker.
fn region_text(root: &Path, doc: &Doc, region: &Region) -> Result<String, String> {
    let dir = match region.folder {
        "." => root.join(doc.root),
        folder => root.join(doc.root).join(folder),
    };
    let siblings = sibling_region_folders(doc, region);
    let entries = entry_files(&dir, &siblings)?;
    if entries.is_empty() {
        return Err(format!(
            "{} holds no entry files, so the `{}` region has nothing to fold",
            dir.display(),
            region.name
        ));
    }
    let doc_dir = Path::new(doc.path).parent().unwrap_or(Path::new(""));
    let mut texts = Vec::with_capacity(entries.len());
    for path in &entries {
        let text = read(path)?.trim_end().to_owned();
        // An entry with no text carries nothing, and folding it in leaves a
        // hole where its entry belongs: a blank line inside a table, an empty
        // item in the name list. The fold would then write the hole into the
        // document and `--check` would report the document up to date with
        // it, so refuse the file instead.
        if text.is_empty() {
            return Err(format!(
                "{} holds `{}`, whose text is empty, so the fold would leave a hole where its entry belongs",
                dir.display(),
                file_name(path)
            ));
        }
        // A table row is one line, so a `Lines` entry that spans lines
        // would fold into a broken table and the document would still be
        // "up to date" with it. Refuse instead of writing it.
        if region.join == Join::Lines && text.contains('\n') {
            return Err(format!(
                "{} holds `{}`, whose text spans more than one line, and the `{}` region joins its entries one per line",
                dir.display(),
                file_name(path),
                region.name
            ));
        }
        // An entry file's links resolve from the entry folder, where the
        // Markdown check reads them; the document's links resolve from
        // the document's own folder. The fold writes the document's
        // spelling, so moving a paragraph out and back changes no link
        // target a reader or a checker sees in the document (D-Q790 did
        // the same re-relativisation once for its folders).
        texts.push(rebase(&text, &dir, &root.join(doc_dir)));
    }
    let before = region.before.replace("{count}", &words(texts.len()));
    let body = match region.join {
        Join::Lines => texts.join("\n"),
        Join::Paragraphs => texts.join("\n\n"),
        Join::NameList => {
            let last = texts.len() - 1;
            let mut out = String::new();
            for (index, text) in texts.iter().enumerate() {
                if index > 0 {
                    out.push_str(if index == last { " and " } else { ", " });
                }
                out.push_str(text);
            }
            out
        }
    };
    Ok(format!("{before}{body}{}", region.after))
}

/// The folders of the document's other regions. Only a region that reads
/// the root itself (`folder "."`) can hold another region's folder beside
/// the entries it reads; inside a named region's folder nothing but that
/// region's entry files may sit, so `entry_files` refuses a nested
/// directory there like any other stray and a misplaced region folder
/// cannot hide (fourth-pass self-review of 80d6a54d8, check 4).
fn sibling_region_folders<'a>(doc: &'a Doc, region: &Region) -> Vec<&'a str> {
    if region.folder != "." {
        return Vec::new();
    }
    doc.regions
        .iter()
        .map(|region| region.folder)
        .filter(|folder| *folder != ".")
        .collect()
}

/// A region folder's entry files, sorted by name. Anything the folder
/// holds that is not a `NNN-slug.md` file is an error: a leftover of a
/// rename, a stray artifact or a nested folder would otherwise drop out
/// of the fold without a word, and a name without the three-digit prefix
/// would sort among its siblings with no meaning. `siblings` names the
/// folders of the document's other regions, which a document whose root
/// is itself a region's folder holds beside this one — and it is empty
/// for every other region, so the exemption cannot swallow a stray
/// directory inside a named region's folder.
fn entry_files(dir: &Path, siblings: &[&str]) -> Result<Vec<PathBuf>, String> {
    let read =
        fs::read_dir(dir).map_err(|error| format!("could not read {}: {error}", dir.display()))?;
    let mut files = Vec::new();
    for entry in read {
        let entry = entry.map_err(|error| format!("could not read {}: {error}", dir.display()))?;
        let path = entry.path();
        if !path.is_file() {
            let name = file_name(&path);
            if siblings.contains(&name.as_str()) {
                continue;
            }
            return Err(format!(
                "{} holds `{}`, which is not a file, so the fold would skip it",
                dir.display(),
                name
            ));
        }
        match path.extension().and_then(|ext| ext.to_str()) {
            Some("md") => {
                if !entry_name_is_ordered(&file_name(&path)) {
                    return Err(format!(
                        "{} holds `{}`, which is not named `NNN-slug.md`; the three-digit prefix is what puts it in order",
                        dir.display(),
                        file_name(&path)
                    ));
                }
                files.push(path)
            }
            Some(other) => {
                return Err(format!(
                    "{} holds `{other}`, which is not a Markdown entry file",
                    dir.display()
                ));
            }
            None => {
                return Err(format!(
                    "{} holds `{}`, which has no extension",
                    dir.display(),
                    path.display()
                ));
            }
        }
    }
    files.sort_by_key(|left| file_name(left));
    Ok(files)
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default()
}

/// An entry file name: three digits, a hyphen, a slug of lower-case
/// letters, digits and hyphens, and the `.md` extension. The prefix is
/// what puts an entry in order, so a name without one is refused rather
/// than sorted among its siblings with no meaning.
fn entry_name_is_ordered(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".md") else {
        return false;
    };
    let bytes = stem.as_bytes();
    if bytes.len() < 5 || bytes[3] != b'-' || !bytes[..3].iter().all(u8::is_ascii_digit) {
        return false;
    }
    let slug = &stem[4..];
    !slug.is_empty()
        && slug
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// Rewrite the target of every inline link `[text](target)` in `text` so
/// that it resolves from `to` rather than from `from`. The scan and the
/// remote, anchor and mailto exclusions are the Markdown check's own, so
/// a target that check ignores is left exactly as it is.
fn rebase(text: &str, from: &Path, to: &Path) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("](") {
        let after = &rest[start + 2..];
        let end = after
            .find(|c: char| c == ')' || c.is_whitespace())
            .unwrap_or(after.len());
        let target = after[..end].trim_start_matches('<').trim_end_matches('>');
        out.push_str(&rest[..start + 2]);
        if !target.is_empty() {
            out.push_str(&rebase_target(target, from, to));
        }
        rest = &after[end..];
    }
    out.push_str(rest);
    out
}

/// One link target, rebased. A fragment or query after the path is kept
/// and percent escapes are left alone, so only the path's spelling moves.
fn rebase_target(target: &str, from: &Path, to: &Path) -> String {
    if target.contains("://") || target.starts_with("mailto:") || target.starts_with('#') {
        return target.to_owned();
    }
    let (path, tail) = match target.find(['#', '?']) {
        Some(index) => (&target[..index], &target[index..]),
        None => (target, ""),
    };
    if path.is_empty() {
        return target.to_owned();
    }
    let mut resolved = parts(from);
    for component in path.split('/') {
        match component {
            "" | "." => {}
            ".." => {
                resolved.pop();
            }
            other => resolved.push(other.to_owned()),
        }
    }
    let base = parts(to);
    let shared = base
        .iter()
        .zip(resolved.iter())
        .take_while(|(left, right)| left == right)
        .count();
    let mut out = String::new();
    for _ in shared..base.len() {
        out.push_str("../");
    }
    out.push_str(&resolved[shared..].join("/"));
    if out.is_empty() {
        out.push('.');
    }
    format!("{out}{tail}")
}

/// A path's components as strings, without the root or the current-dir
/// markers, which every path here shares.
fn parts(path: &Path) -> Vec<String> {
    path.components()
        .filter_map(|component| match component {
            std::path::Component::Normal(name) => Some(name.to_string_lossy().to_string()),
            std::path::Component::ParentDir => Some("..".to_owned()),
            _ => None,
        })
        .collect()
}

fn read(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|error| format!("could not read {}: {error}", path.display()))
}

/// A count in words, the spelling the script oracle's README already uses
/// for its own count. Past nine hundred ninety-nine the digits stand,
/// which no folder here reaches and which a test pins.
fn words(count: usize) -> String {
    const ONES: [&str; 20] = [
        "zero",
        "one",
        "two",
        "three",
        "four",
        "five",
        "six",
        "seven",
        "eight",
        "nine",
        "ten",
        "eleven",
        "twelve",
        "thirteen",
        "fourteen",
        "fifteen",
        "sixteen",
        "seventeen",
        "eighteen",
        "nineteen",
    ];
    const TENS: [&str; 10] = [
        "", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
    ];
    if count > 999 {
        return count.to_string();
    }
    if count == 0 {
        return "zero".to_owned();
    }
    let mut out = String::new();
    let hundreds = count / 100;
    let rest = count % 100;
    if hundreds > 0 {
        out.push_str(ONES[hundreds]);
        out.push_str(" hundred");
        if rest > 0 {
            out.push(' ');
        }
    }
    if rest > 0 {
        if rest < 20 {
            out.push_str(ONES[rest]);
        } else {
            out.push_str(TENS[rest / 10]);
            if !rest.is_multiple_of(10) {
                out.push('-');
                out.push_str(ONES[rest % 10]);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// The sample document's three regions, one per join.
    const SAMPLE_REGIONS: &[Region] = &[
        Region {
            name: "rows",
            folder: "rows",
            join: Join::Lines,
            before: "| Crate | Phase |\n| --- | --- |\n",
            after: "",
        },
        Region {
            name: "notes",
            folder: "notes",
            join: Join::Paragraphs,
            before: "",
            after: "",
        },
        Region {
            name: "sets",
            folder: ".",
            join: Join::NameList,
            before: "Every set is named here, {count} in all: ",
            after: ".",
        },
    ];

    /// The sample document and entries every fold test builds, so the
    /// three joins are proved on a shape the real tree need not hold.
    struct Sample {
        dir: ferroan_testkit::TempDir,
    }

    impl Sample {
        fn new() -> Sample {
            Sample {
                dir: ferroan_testkit::TempDir::new("ferroan-fold"),
            }
        }

        fn root(&self) -> &Path {
            self.dir.path()
        }

        fn write(&self, path: &str, text: &str) {
            let full = self.root().join(path);
            fs::create_dir_all(full.parent().expect("a parent")).expect("create the folder");
            fs::write(full, text).expect("write");
        }

        fn read(&self, path: &str) -> String {
            fs::read_to_string(self.root().join(path)).expect("read")
        }

        fn doc(&self) -> Doc {
            Doc {
                name: "sample",
                path: "SAMPLE.md",
                root: "entries",
                regions: SAMPLE_REGIONS,
            }
        }

        /// A document whose three markers hold stale text, with one entry
        /// per region.
        fn stale_document() -> Sample {
            let sample = Sample::new();
            sample.write(
                "SAMPLE.md",
                "# Sample\n\n<!-- ferroan-fold:begin rows -->\nstale\n<!-- ferroan-fold:end rows -->\n\
                 mid\n\n<!-- ferroan-fold:begin notes -->\nstale\n<!-- ferroan-fold:end notes -->\n\
                 <!-- ferroan-fold:begin sets -->\nstale\n<!-- ferroan-fold:end sets -->\n",
            );
            sample.write("entries/rows/002-b.md", "| b | 1 |\n");
            sample.write("entries/rows/001-a.md", "| a | 0 |\n");
            sample.write("entries/notes/001-one.md", "First.\n");
            sample.write("entries/notes/002-two.md", "Second.\n");
            sample.write("entries/001-set-x.md", "`x` (Q1)");
            sample.write("entries/002-set-y.md", "`y` (Q2)");
            sample
        }
    }

    #[test]
    fn each_join_folds_in_name_order() {
        let sample = Sample::stale_document();
        let doc = sample.doc();
        let folded = fold(sample.root(), &doc).expect("fold");
        assert_eq!(
            folded,
            "# Sample\n\n<!-- ferroan-fold:begin rows -->\n\
             | Crate | Phase |\n| --- | --- |\n| a | 0 |\n| b | 1 |\n<!-- ferroan-fold:end rows -->\n\
             mid\n\n<!-- ferroan-fold:begin notes -->\nFirst.\n\nSecond.\n<!-- ferroan-fold:end notes -->\n\
             <!-- ferroan-fold:begin sets -->\nEvery set is named here, two in all: `x` (Q1) and `y` (Q2).\n\
             <!-- ferroan-fold:end sets -->\n"
        );
    }

    #[test]
    fn the_fold_is_idempotent_and_the_check_names_a_stale_document() {
        let sample = Sample::stale_document();
        let owned = sample.doc();
        let docs: Vec<&Doc> = vec![&owned];
        let found = stale(sample.root(), &docs).expect("stale");
        assert_eq!(
            found,
            vec!["SAMPLE.md: the generated section is out of date".to_owned()]
        );
        let folded = fold(sample.root(), &owned).expect("fold");
        assert_eq!(
            write(sample.root(), &docs).expect("write"),
            vec!["SAMPLE.md".to_owned()]
        );
        assert_eq!(sample.read("SAMPLE.md"), folded);
        assert!(stale(sample.root(), &docs).expect("stale again").is_empty());
        assert!(write(sample.root(), &docs).expect("write again").is_empty());
        assert_eq!(fold(sample.root(), &sample.doc()).expect("refold"), folded);
    }

    #[test]
    fn a_missing_or_unbalanced_marker_is_an_error() {
        let sample = Sample::new();
        sample.write("SAMPLE.md", "# Sample\n");
        sample.write("entries/rows/001-a.md", "| a | 0 |");
        sample.write("entries/notes/001-n.md", "Note.");
        sample.write("entries/001-set-x.md", "`x`");
        let err = fold(sample.root(), &sample.doc()).expect_err("no markers");
        assert!(
            err.contains("holds no `<!-- ferroan-fold:begin rows -->` marker line"),
            "{err}"
        );

        let half = Sample::new();
        half.write(
            "SAMPLE.md",
            "<!-- ferroan-fold:begin rows -->\nx\n\n<!-- ferroan-fold:begin notes -->\ny\n<!-- ferroan-fold:end notes -->\n",
        );
        half.write("entries/rows/001-a.md", "| a | 0 |");
        half.write("entries/notes/001-n.md", "Note.");
        half.write("entries/001-x.md", "`x`");
        let err = fold(half.root(), &half.doc()).expect_err("unbalanced");
        assert!(
            err.contains("holds no `<!-- ferroan-fold:end rows -->` marker line"),
            "{err}"
        );
    }

    #[test]
    fn a_document_carrying_a_region_twice_is_refused_not_folded_to_itself() {
        // A merge resolution that kept both sides of a region pair — the
        // very duplication this task removes from docs/TESTING.md — folds
        // to itself under the first pair alone: the first body is replaced
        // with the region's text and everything from the first end marker
        // on is copied verbatim, so `--check` reports the section up to
        // date with the second copy frozen forever (first-pass self-review
        // of 40c0c5fdc, check 4). Refuse instead, naming the document and
        // the region.
        let sample = Sample::new();
        sample.write(
            "SAMPLE.md",
            "<!-- ferroan-fold:begin rows -->\n\
             | Crate | Phase |\n| --- | --- |\n| a | 0 |\n\
             <!-- ferroan-fold:end rows -->\n\
             mid\n\
             <!-- ferroan-fold:begin rows -->\nsecond copy\n\
             <!-- ferroan-fold:end rows -->\n\
             <!-- ferroan-fold:begin notes -->\nFirst.\n\
             <!-- ferroan-fold:end notes -->\n\
             <!-- ferroan-fold:begin sets -->\nEvery set is named here, one in all: `x`.\n\
             <!-- ferroan-fold:end sets -->\n",
        );
        sample.write("entries/rows/001-a.md", "| a | 0 |\n");
        sample.write("entries/notes/001-n.md", "First.\n");
        sample.write("entries/001-set-x.md", "`x`");
        let owned = sample.doc();
        let docs: Vec<&Doc> = vec![&owned];
        let err = fold(sample.root(), &owned).expect_err("a region carried twice");
        assert!(err.contains("SAMPLE.md"), "{err}");
        assert!(err.contains("the `rows` region holds 2"), "{err}");
        let err = stale(sample.root(), &docs).expect_err("stale on a duplicate");
        assert!(err.contains("SAMPLE.md"), "{err}");
        // The same document without the second pair folds to itself and
        // checks clean, so the refusal is about the duplicate and not the
        // content: the first copy above is exactly what the entries fold
        // to, which is the state the old code passed silently.
        let single = Sample::new();
        single.write(
            "SAMPLE.md",
            "<!-- ferroan-fold:begin rows -->\n\
             | Crate | Phase |\n| --- | --- |\n| a | 0 |\n\
             <!-- ferroan-fold:end rows -->\n\
             mid\n\
             <!-- ferroan-fold:begin notes -->\nFirst.\n\
             <!-- ferroan-fold:end notes -->\n\
             <!-- ferroan-fold:begin sets -->\nEvery set is named here, one in all: `x`.\n\
             <!-- ferroan-fold:end sets -->\n",
        );
        single.write("entries/rows/001-a.md", "| a | 0 |\n");
        single.write("entries/notes/001-n.md", "First.\n");
        single.write("entries/001-set-x.md", "`x`");
        let owned = single.doc();
        let folded = fold(single.root(), &owned).expect("the single pair folds");
        assert_eq!(folded, single.read("SAMPLE.md"));
        let docs: Vec<&Doc> = vec![&owned];
        assert!(
            stale(single.root(), &docs)
                .expect("stale on the single pair")
                .is_empty()
        );
    }

    #[test]
    fn regions_out_of_order_are_refused_not_sliced() {
        // `fold` walks a document's regions in the order its `Doc` declares
        // and copies the text between them, so a document whose marker pairs
        // sit in another order would slice `text[cursor..body_start]` with
        // `body_start` behind `cursor` and panic where every sibling refusal
        // returns an error (first-pass self-review of dabac32e6, check 4). A
        // merge resolution that moved one of docs/TESTING.md's five regions
        // past another is the shape that reaches it. Refuse, naming the
        // document and the region whose markers fell behind the cursor. The
        // guard is `e4dcfd284`'s, this item's first fold commit, and this
        // test is its witness: deleting the guard reddens this test alone,
        // which then panics on the reversed slice.
        let sample = Sample::new();
        sample.write(
            "SAMPLE.md",
            "<!-- ferroan-fold:begin notes -->\nFirst.\n\
             <!-- ferroan-fold:end notes -->\n\
             mid\n\
             <!-- ferroan-fold:begin rows -->\n\
             | Crate | Phase |\n| --- | --- |\n| a | 0 |\n\
             <!-- ferroan-fold:end rows -->\n\
             <!-- ferroan-fold:begin sets -->\nEvery set is named here, one in all: `x`.\n\
             <!-- ferroan-fold:end sets -->\n",
        );
        sample.write("entries/rows/001-a.md", "| a | 0 |\n");
        sample.write("entries/notes/001-n.md", "First.\n");
        sample.write("entries/001-set-x.md", "`x`");
        let owned = sample.doc();
        let docs: Vec<&Doc> = vec![&owned];
        let err = fold(sample.root(), &owned).expect_err("regions out of order");
        assert!(err.contains("SAMPLE.md"), "{err}");
        assert!(
            err.contains("the `notes` region's markers are out of order"),
            "{err}"
        );
        let err = stale(sample.root(), &docs).expect_err("stale on an order");
        assert!(err.contains("SAMPLE.md"), "{err}");
        // The same content in the declared order folds to itself and checks
        // clean, so the refusal is about the order and not the entries.
        let single = Sample::new();
        single.write(
            "SAMPLE.md",
            "<!-- ferroan-fold:begin rows -->\n\
             | Crate | Phase |\n| --- | --- |\n| a | 0 |\n\
             <!-- ferroan-fold:end rows -->\n\
             mid\n\
             <!-- ferroan-fold:begin notes -->\nFirst.\n\
             <!-- ferroan-fold:end notes -->\n\
             <!-- ferroan-fold:begin sets -->\nEvery set is named here, one in all: `x`.\n\
             <!-- ferroan-fold:end sets -->\n",
        );
        single.write("entries/rows/001-a.md", "| a | 0 |\n");
        single.write("entries/notes/001-n.md", "First.\n");
        single.write("entries/001-x.md", "`x`");
        let owned = single.doc();
        let folded = fold(single.root(), &owned).expect("the declared order folds");
        assert_eq!(folded, single.read("SAMPLE.md"));
        let docs: Vec<&Doc> = vec![&owned];
        assert!(
            stale(single.root(), &docs)
                .expect("stale on the declared order")
                .is_empty()
        );
    }

    #[test]
    fn a_missing_an_empty_and_a_stray_folder_are_each_an_error() {
        let sample = Sample::new();
        marked_document(&sample);
        sample.write("entries/notes/001-n.md", "Note.");
        sample.write("entries/001-set-x.md", "`x`");
        let err = fold(sample.root(), &sample.doc()).expect_err("no rows folder");
        assert!(err.contains("could not read"), "{err}");
        assert!(
            err.contains(&host_path(sample.root(), "entries/rows")),
            "{err}"
        );

        let empty = Sample::new();
        marked_document(&empty);
        fs::create_dir_all(empty.root().join("entries/rows")).expect("the folder");
        empty.write("entries/notes/001-n.md", "Note.");
        empty.write("entries/001-set-x.md", "`x`");
        let err = fold(empty.root(), &empty.doc()).expect_err("an empty folder");
        assert!(err.contains("holds no entry files"), "{err}");
        assert!(err.contains("the `rows` region"), "{err}");

        let stray = Sample::new();
        marked_document(&stray);
        stray.write("entries/rows/001-a.md", "| a | 0 |");
        stray.write("entries/notes/001-n.md", "Note.");
        stray.write("entries/001-set-x.md", "`x`");
        stray.write("entries/rows/notes.txt", "stray");
        let err = fold(stray.root(), &stray.doc()).expect_err("a stray file");
        assert!(err.contains("not a Markdown entry file"), "{err}");
    }

    #[test]
    fn a_nested_directory_inside_a_named_region_folder_is_refused() {
        // The sibling exemption exists for a document whose root is itself
        // a region's folder, where another region's folder legitimately
        // sits beside the entries that region reads. Inside a named
        // region's folder nothing but entry files may sit, so a nested
        // directory — a misplaced region folder or a stray artifact — is
        // refused like any other non-file entry, and cannot hide the way
        // it silently did while the exemption applied to every region
        // (fourth-pass self-review of 80d6a54d8, check 4).
        let sample = Sample::stale_document();
        // A directory named after a sibling region, inside the rows region:
        // exactly the shape the old exemption swallowed for every region.
        sample.write("entries/rows/notes/001-x.md", "| x | 9 |");
        let err = fold(sample.root(), &sample.doc()).expect_err("a sibling-named folder in rows");
        assert!(
            err.contains(&host_path(sample.root(), "entries/rows")),
            "{err}"
        );
        assert!(err.contains("notes"), "{err}");
        // The exemption still serves its purpose: the `sets` region reads
        // the root, where `rows` and `notes` sit beside it, and the same
        // document folds clean once the stray directory is gone.
        fs::remove_dir_all(sample.root().join("entries/rows/notes")).expect("remove the stray");
        let folded = fold(sample.root(), &sample.doc()).expect("the stray removed");
        assert!(
            folded.contains("Every set is named here, two in all: `x` (Q1) and `y` (Q2)."),
            "{folded}"
        );
    }

    /// A document whose three markers are in place, for the folder tests.
    fn marked_document(sample: &Sample) {
        sample.write(
            "SAMPLE.md",
            "<!-- ferroan-fold:begin rows -->\nx\n<!-- ferroan-fold:end rows -->\n\
             <!-- ferroan-fold:begin notes -->\ny\n<!-- ferroan-fold:end notes -->\n\
             <!-- ferroan-fold:begin sets -->\nz\n<!-- ferroan-fold:end sets -->\n",
        );
    }

    /// A path under `root` spelled the way the fold's own errors spell it:
    /// the host's separators, each component pushed one at a time as
    /// `region_text` pushes the document root and the region folder. A
    /// Windows runner therefore reads `…\entries\rows` where every other
    /// host reads `…/entries/rows`, and the folder assertions hold on all
    /// of them. The literal `"entries/rows"` these replaced reddened
    /// #875's windows-latest run on the backslash rendering alone: the
    /// error named the folder, but with the host's separator, and a
    /// `contains` against the slash spelling missed it.
    fn host_path(root: &Path, relative: &str) -> String {
        let mut path = root.to_path_buf();
        for component in relative.split('/') {
            path.push(component);
        }
        path.display().to_string()
    }

    #[test]
    fn an_entry_name_without_its_prefix_is_refused() {
        assert!(entry_name_is_ordered("001-ferroan-types.md"));
        assert!(entry_name_is_ordered("083-save-appearance.md"));
        assert!(entry_name_is_ordered("001-a.md"));
        assert!(!entry_name_is_ordered("ferroan-types.md"));
        assert!(!entry_name_is_ordered("01-ferroan-types.md"));
        assert!(!entry_name_is_ordered("0001-ferroan-types.md"));
        assert!(!entry_name_is_ordered("001-ferroan_types.md"));
        assert!(!entry_name_is_ordered("001-Ferroan.md"));
        assert!(!entry_name_is_ordered("001-.md"));
        assert!(!entry_name_is_ordered("001-ferroan-types.txt"));
        // The real tree's names all pass, which the verbatim test above
        // reads through `entry_files` and would have failed on.
        let root = crate::repo_root();
        for doc in DOCS {
            for region in doc.regions {
                let dir = match region.folder {
                    "." => root.join(doc.root),
                    folder => root.join(doc.root).join(folder),
                };
                let siblings = sibling_region_folders(doc, region);
                for path in entry_files(&dir, &siblings).expect("entry files") {
                    assert!(
                        entry_name_is_ordered(&file_name(&path)),
                        "{}",
                        path.display()
                    );
                }
            }
        }
    }

    #[test]
    fn a_multiline_entry_in_a_lines_region_is_refused() {
        let sample = Sample::new();
        marked_document(&sample);
        sample.write("entries/rows/001-a.md", "| a | 0 |\n| b | 1 |\n");
        sample.write("entries/notes/001-n.md", "Note.");
        sample.write("entries/001-set-x.md", "`x`");
        let err = fold(sample.root(), &sample.doc()).expect_err("two rows in one entry");
        assert!(err.contains("spans more than one line"), "{err}");
        assert!(err.contains("001-a.md"), "{err}");
    }

    #[test]
    fn an_empty_entry_is_refused_in_every_join() {
        // Each join would fold an empty entry into a hole the document then
        // carries: a blank line inside the table, an empty paragraph, an empty
        // item in the name list. Once the hole is written `--check` compares
        // the fold with the document and reports both as up to date, so the
        // file has to be refused where it is read.
        let sample = Sample::stale_document();
        let doc = sample.doc();
        // One region at a time, each put back before the next: `fold` reads
        // the regions in order, so a second empty entry would be answered by
        // the first region's error and name the wrong file.
        for (path, name, held) in [
            ("entries/notes/001-one.md", "001-one.md", "First.\n"),
            ("entries/rows/002-b.md", "002-b.md", "| b | 1 |\n"),
            ("entries/002-set-y.md", "002-set-y.md", "`y` (Q2)"),
        ] {
            for blank in ["", "\n", "   \n\n"] {
                sample.write(path, blank);
                let err = fold(sample.root(), &doc).expect_err("an empty entry");
                assert!(err.contains("whose text is empty"), "{err}");
                assert!(err.contains(name), "{err}");
            }
            sample.write(path, held);
        }
        // The same document folds once every entry holds text, and holds no
        // hole: two adjacent rows, two paragraphs, and a two-item name list.
        let text = fold(sample.root(), &doc).expect("the entries fold");
        assert!(
            text.contains("| Crate | Phase |\n| --- | --- |\n| a | 0 |\n| b | 1 |\n"),
            "{text}"
        );
        assert!(text.contains("First.\n\nSecond."), "{text}");
        assert!(
            text.contains("two in all: `x` (Q1) and `y` (Q2)."),
            "{text}"
        );
    }

    #[test]
    fn no_two_regions_of_a_document_share_a_name() {
        // `markers` finds a region's pair by name, so a repeated name
        // would fold the wrong text into the wrong place.
        for doc in DOCS {
            let mut names: Vec<&str> = doc.regions.iter().map(|region| region.name).collect();
            let count = names.len();
            names.sort_unstable();
            names.dedup();
            assert_eq!(names.len(), count, "{} repeats a region name", doc.path);
        }
    }

    #[test]
    fn the_count_is_spelled_the_way_the_readme_spells_it() {
        assert_eq!(words(83), "eighty-three");
        assert_eq!(words(0), "zero");
        assert_eq!(words(1), "one");
        assert_eq!(words(13), "thirteen");
        assert_eq!(words(20), "twenty");
        assert_eq!(words(100), "one hundred");
        assert_eq!(words(101), "one hundred one");
        assert_eq!(words(245), "two hundred forty-five");
        assert_eq!(words(999), "nine hundred ninety-nine");
        assert_eq!(words(1000), "1000");
    }

    #[test]
    fn the_real_tree_is_folded_and_every_entry_is_verbatim() {
        // The project manager folds the real tree once a day as one
        // documentation-only pull request, so a pull request that adds entry
        // files only carries an unfolded tree by design: `cargo xtask ci
        // scope` reports `folded=false` for its diff, the staleness step
        // stays off, and this test must not fail the pull request on a
        // section its own diff did not touch (D-Q797). CI sets
        // FERROAN_FOLD_REAL_TREE wherever the staleness step runs — a push to
        // main, a nightly, a manual run and a pull request whose diff touches
        // one of the three documents or this file, the producer — and the
        // test runs in full there; everywhere else it skips with a note, and
        // a hand run sets the variable to check its own tree.
        let asked = std::env::var("FERROAN_FOLD_REAL_TREE")
            .ok()
            .is_some_and(|value| value == "1" || value == "true");
        if !asked {
            eprintln!("skipping the real-tree fold check: set FERROAN_FOLD_REAL_TREE=1 to run it");
            return;
        }
        let root = crate::repo_root();
        for doc in DOCS {
            let text = fs::read_to_string(root.join(doc.path)).expect("read");
            assert_eq!(
                fold(&root, doc).expect("fold"),
                text,
                "{} is out of date",
                doc.path
            );
            let doc_dir = root.join(Path::new(doc.path).parent().unwrap_or(Path::new("")));
            for region in doc.regions {
                let dir = match region.folder {
                    "." => root.join(doc.root),
                    folder => root.join(doc.root).join(folder),
                };
                let siblings = sibling_region_folders(doc, region);
                for path in entry_files(&dir, &siblings).expect("entry files") {
                    let entry = fs::read_to_string(&path).expect("read");
                    let entry = rebase(entry.trim_end(), &dir, &doc_dir);
                    assert!(
                        text.contains(&entry),
                        "{}'s entry {} is not verbatim in {}",
                        doc.path,
                        file_name(&path),
                        doc.path
                    );
                }
            }
        }
    }

    #[test]
    fn the_real_tree_holds_no_entry_the_fold_would_refuse() {
        // The structural refusals — a stray file or a nested directory in a region folder, a name
        // without the three-digit prefix, an entry whose text is empty, an
        // entry spanning more than one line in a region that joins one entry
        // per line, a missing or empty folder, a document carrying a
        // region's marker pair twice — must redden the pull request that
        // adds the defect, not the next day's fold. The gated test above
        // and the `fold-entries --check` step are both off for a pull request
        // that adds entry files only, and `an_entry_name_without_its_prefix_is_refused`
        // walks the names but not the entry texts, so this ungated walk of
        // the same folders is what catches a malformed entry before it
        // lands. It asserts only that the fold succeeds, never what it
        // produces, so an entry file added and not yet folded does not fail
        // it: the fold reads every entry through the same `region_text` the
        // tool runs, and every refusal names the folder and the file.
        let root = crate::repo_root();
        for doc in DOCS {
            match fold(&root, doc) {
                Ok(_) => {}
                Err(error) => panic!("{} holds an entry the fold would refuse: {error}", doc.path),
            }
        }
    }

    #[test]
    fn every_recording_set_has_a_naming_entry_and_every_entry_has_a_set() {
        // The script-oracle document's roster and its spelled count come from
        // the naming folder alone, so a set the tool records without its
        // entry leaves the README naming ninety-two sets while the task
        // writes ninety-three, and `fold-entries --check` still reports the
        // section up to date because the document equals what its entries
        // fold to. The fixtures are the other end of the same tie: the task
        // writes one `<set>.sha256` per set and
        // `crates/ferroan-scripting/tests/script_oracle_digests.rs` verifies
        // every pair without an edit, so the two folders' stems have to agree
        // in both directions. Ungated, like the walk above, because a pull
        // request that adds a set and forgets its entry must redden that pull
        // request rather than leave the document stating a wrong count.
        let root = crate::repo_root();
        let naming = root.join("tools/script-oracle/naming");
        let fixtures = root.join("fixtures/script-oracle");
        let names = |dir: &Path| -> Vec<String> {
            let rows = match fs::read_dir(dir) {
                Ok(rows) => rows,
                Err(error) => panic!("could not read {}: {error}", dir.display()),
            };
            let mut out: Vec<String> = Vec::new();
            for row in rows {
                out.push(
                    row.expect("a directory row")
                        .file_name()
                        .to_string_lossy()
                        .into_owned(),
                );
            }
            out.sort();
            out
        };
        let mut entries: Vec<String> = Vec::new();
        for name in names(&naming) {
            assert!(
                entry_name_is_ordered(&name),
                "{} holds `{}`, which is not named `NNN-slug.md`",
                naming.display(),
                name
            );
            let stem = name.strip_suffix(".md").expect("a Markdown entry");
            entries.push(stem[4..].to_string());
        }
        let mut sets: Vec<String> = Vec::new();
        for name in names(&fixtures) {
            if let Some(set) = name.strip_suffix(".sha256") {
                sets.push(set.to_string());
            }
        }
        // The folder reads in its `NNN-` prefix order and the fixtures in
        // their file-name order, which is not their stem order (`hash.sha256`
        // sorts after `hash-lone-surrogate.sha256`, the hyphen being below
        // the dot), so both lists are sorted by name before the comparison;
        // the prefix order the document reads in is the fold's own and the
        // gated real-tree test above is what pins it.
        entries.sort();
        sets.sort();
        assert!(
            !entries.is_empty(),
            "{} holds no recording set, so the document's roster is empty",
            naming.display()
        );
        assert_eq!(
            entries,
            sets,
            "{}'s entries and the sets the task writes disagree; every set needs a \
             `NNN-<set>.md` entry here and every entry a `fixtures/script-oracle/<set>.sha256`",
            naming.display()
        );
    }

    #[test]
    fn rebasing_a_link_is_reversible_and_leaves_the_other_targets_alone() {
        // `deep` stands for an entry folder and `docs` for the folder of
        // the document that folds it, the two ends a Q797 entry moves
        // between.
        let deep = Path::new("/repo/docs/testing/entries/honest-status");
        let docs = Path::new("/repo/docs");
        for target in [
            "../fixtures/caps/README.md",
            "../../crates/ferroan-scene/README.md",
            "DECISIONS.md",
            "https://example.com/a.md",
            "mailto:someone@example.com",
            "#an-anchor",
            "../fixtures/x.md#fragment",
            "../fixtures/x.md?query=1",
        ] {
            let out = rebase_target(target, docs, deep);
            assert_eq!(
                rebase_target(&out, deep, docs),
                target,
                "{target} did not round trip"
            );
        }
        assert_eq!(
            rebase_target("DECISIONS.md", docs, deep),
            "../../../DECISIONS.md"
        );
        assert_eq!(
            rebase_target("../fixtures/caps/README.md", docs, deep),
            "../../../../fixtures/caps/README.md"
        );
        assert_eq!(
            rebase_target("../fixtures/x.md#fragment", docs, deep),
            "../../../../fixtures/x.md#fragment"
        );
        let text = "See [caps](DECISIONS.md) and [the pin](https://example.com) and \
                    [an anchor](#x) and a mailto and [angle](docs/LIMITS.md).";
        let rebased = rebase(text, docs, deep);
        assert_eq!(
            rebased,
            "See [caps](../../../DECISIONS.md) and [the pin](https://example.com) and \
             [an anchor](#x) and a mailto and [angle](../../../docs/LIMITS.md)."
        );
        assert_eq!(rebase(&rebased, deep, docs), text);
    }

    #[test]
    fn every_region_folder_exists_and_no_two_regions_share_one() {
        // A guard on the layout the fold reads: a renamed region folder
        // would leave the fold reading an orphan and the document's
        // section stale, so every region's folder must exist, must sit
        // under its document's root, and must not be read by two regions.
        let root = crate::repo_root();
        let mut seen: Vec<PathBuf> = Vec::new();
        for doc in DOCS {
            assert!(
                root.join(doc.root).is_dir(),
                "{} is missing",
                root.join(doc.root).display()
            );
            for region in doc.regions {
                let dir = match region.folder {
                    "." => PathBuf::from(doc.root),
                    folder => PathBuf::from(doc.root).join(folder),
                };
                assert!(dir.starts_with(doc.root), "{}", dir.display());
                assert!(
                    !seen.contains(&dir),
                    "{} is read by two regions",
                    dir.display()
                );
                seen.push(dir);
            }
        }
        assert_eq!(
            seen.len(),
            DOCS.iter().map(|doc| doc.regions.len()).sum::<usize>()
        );
    }

    #[test]
    fn an_unknown_document_name_is_refused() {
        assert_eq!(
            names(),
            "architecture, testing, script-oracle",
            "the usage line and the error message both read this"
        );
        // The name list is only half the claim: the refusals themselves are
        // what a hand run meets, and nothing drove them until now, so all
        // three paths through `run` that exit 2 are asserted here the way
        // `cargo xtask fold-entries` reaches them. A known name is not driven
        // with `--check` absent, because `run` without `--check` writes the
        // documents in place, and the table's own names are pinned by the
        // usage-line test below and by `the_real_tree_is_folded_and_every_entry_is_verbatim`.
        assert_eq!(run(&["--doc", "no-such-document"]), ExitCode::from(2));
        assert_eq!(run(&["--doc"]), ExitCode::from(2));
        assert_eq!(run(&["--nonsense"]), ExitCode::from(2));
        assert_eq!(
            run(&["--check", "--doc", "no-such-document"]),
            ExitCode::from(2)
        );
    }

    #[test]
    fn the_usage_line_lists_the_documents_the_fold_takes() {
        // The help text hardcodes the three names while `names()` reads them
        // from the table, so a document added to `DOCS` and not to `usage()`
        // would leave the help lying with no gate to say so. The test rebuilds
        // the list from the table and requires the line to carry it.
        let expected: Vec<&str> = DOCS.iter().map(|doc| doc.name).collect();
        let usage = crate::usage();
        let line = usage
            .lines()
            .find(|line| line.contains("fold-entries"))
            .expect("the usage carries a fold-entries line");
        let listed = format!("--doc {}", expected.join("|"));
        assert!(
            line.contains(&listed),
            "the usage line does not carry `{listed}`, which the document table reads"
        );
    }
}

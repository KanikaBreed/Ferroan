#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Captures from `tools/regex-oracle --matches` on .NET 10.0.14.

use std::fs;
use std::path::PathBuf;

use ferroan_regex::{MatchError, captures};
use sha2::{Digest, Sha256};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("../../fixtures/regex-match/{name}"))
}

fn escape_line(value: &str) -> String {
    let mut text = String::new();
    for ch in value.chars() {
        match ch {
            '\\' => text.push_str("\\\\"),
            '\n' => text.push_str("\\n"),
            '\r' => text.push_str("\\r"),
            '\t' => text.push_str("\\t"),
            _ => text.push(ch),
        }
    }
    text
}

fn unit_list(units: &[u16]) -> String {
    let mut text = String::new();
    for unit in units {
        text.push_str(&unit.to_string());
        text.push(',');
    }
    text
}

fn record(pattern: &str, subject: &str, start: usize) -> String {
    let mut text = format!(
        "{}\n{}\n{start}\n",
        escape_line(pattern),
        escape_line(subject)
    );
    match captures(pattern, subject, start) {
        Ok(groups) => {
            for group in groups {
                text.push_str(&group.index.to_string());
                text.push('\t');
                text.push_str(&unit_list(&group.units));
                text.push('\n');
            }
            text.push_str("END\n");
        }
        Err(MatchError::Argument { message } | MatchError::Invalid { message }) => {
            text.push_str("ERR\n");
            text.push_str(&message);
            text.push('\n');
        }
        Err(error) => panic!("{pattern:?} on {subject:?} at {start}: {error}"),
    }
    text
}

#[test]
fn captures_match_dotnet_digest_and_literals() {
    let cases: Vec<serde_json::Value> =
        serde_json::from_str(&fs::read_to_string(fixture("cases.json")).unwrap()).unwrap();
    let digest_file: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(fixture("digest.json")).unwrap()).unwrap();
    assert_eq!(digest_file["runtime"], "10.0.14");
    assert_eq!(
        digest_file["pin"],
        "41f18f983bb2bfc82e033fed410d361ba57d5aa4"
    );
    assert_eq!(digest_file["culture"], "en-US");
    let literals: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(fixture("literals.json")).unwrap()).unwrap();
    let rows = literals["cases"].as_array().unwrap();
    assert_eq!(rows.len(), cases.len());
    assert!(rows.len() >= 20, "match sample is too small");
    let mut canonical = String::new();
    for (case, row) in cases.iter().zip(rows) {
        let pattern = case["pattern"].as_str().unwrap();
        let subject = case["subject"].as_str().unwrap();
        let start = usize::try_from(case["start"].as_u64().unwrap()).unwrap();
        assert_eq!(row["pattern"], pattern);
        assert_eq!(row["subject"], subject);
        assert_eq!(
            row["start"].as_u64().unwrap(),
            u64::try_from(start).unwrap()
        );
        let actual = record(pattern, subject, start);
        let expected = row["text"].as_str().unwrap();
        assert_eq!(actual, expected, "pattern {pattern:?} subject {subject:?}");
        canonical.push_str(&actual);
    }
    let digest = format!("{:x}", Sha256::digest(canonical.as_bytes()));
    assert_eq!(digest, digest_file["digest"].as_str().unwrap());
}

/// Patterns that used to overflow a 2 MiB native stack. The backtrack state is
/// on the heap, so the same calls finish on a small thread. Each pattern is a
/// greedy match of its whole subject.
#[test]
fn long_match_stays_on_the_heap() {
    let owned = [
        ("(a|b)*".to_owned(), "a".repeat(3_000)),
        ("(?:\\w+\\s?)*".to_owned(), "ab ".repeat(5_000)),
        ("(\\d)".repeat(4_000), "1".repeat(4_000)),
        ("\\d".repeat(8_000), "1".repeat(8_000)),
    ];
    for (pattern, subject) in owned {
        let width = subject.encode_utf16().count();
        let handle = std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(move || captures(&pattern, &subject, 0))
            .expect("thread");
        let groups = handle.join().expect("join").expect("match");
        let whole = groups.first().expect("group 0");
        assert_eq!(whole.index, 0);
        assert_eq!(whole.units.len(), width);
    }
}

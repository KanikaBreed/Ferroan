#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! First-match checks from `tools/regex-oracle --is-match` on .NET 10.0.14.

use std::fs;
use std::path::PathBuf;

use ferroan_regex::{MatchError, is_match_timeout};
use sha2::{Digest, Sha256};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("../../fixtures/regex-is-match/{name}"))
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

fn record(pattern: &str, subject: &str, start: usize) -> String {
    let mut text = format!(
        "{}\n{}\n{start}\n",
        escape_line(pattern),
        escape_line(subject)
    );
    match is_match_timeout(pattern, subject, start) {
        Ok(found) => {
            text.push_str("OK\t");
            text.push(if found { '1' } else { '0' });
            text.push('\n');
        }
        Err(
            MatchError::Argument { message }
            | MatchError::Invalid { message }
            | MatchError::Timeout { message },
        ) => {
            text.push_str("ERR\n");
            text.push_str(&message);
            text.push('\n');
        }
        Err(error) => panic!("{pattern:?} on {subject:?} at {start}: {error}"),
    }
    text
}

#[test]
fn is_match_matches_dotnet_digest_and_literals() {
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
    assert!(rows.len() >= 4, "is-match sample is too small");
    let mut canonical = String::new();
    for (case, row) in cases.iter().zip(rows) {
        let pattern = case["pattern"].as_str().unwrap();
        let subject = case["subject"].as_str().unwrap();
        let start = usize::try_from(case["start"].as_u64().unwrap()).unwrap();
        assert_eq!(row["pattern"], pattern);
        assert_eq!(row["subject"], subject);
        let actual = record(pattern, subject, start);
        let expected = row["text"].as_str().unwrap();
        assert_eq!(actual, expected, "pattern {pattern:?} subject {subject:?}");
        canonical.push_str(&actual);
    }
    let digest = format!("{:x}", Sha256::digest(canonical.as_bytes()));
    assert_eq!(digest, digest_file["digest"].as_str().unwrap());
}

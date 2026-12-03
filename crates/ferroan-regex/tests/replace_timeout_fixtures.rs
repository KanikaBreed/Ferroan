#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Timed replacements from `tools/regex-oracle --replace-timeout` on .NET 10.0.14.

use std::fs;
use std::path::PathBuf;

use ferroan_regex::{MatchError, replace_timeout};
use sha2::{Digest, Sha256};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join(format!("../../fixtures/regex-replace-timeout/{name}"))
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

fn record(pattern: &str, subject: &str, replacement: &str, count: i32, start: usize) -> String {
    let mut text = format!(
        "{}\n{}\n{}\n{count}\n{start}\n",
        escape_line(pattern),
        escape_line(subject),
        escape_line(replacement)
    );
    match replace_timeout(pattern, subject, replacement, count, start) {
        Ok(value) => {
            text.push_str("OK\t");
            text.push_str(&unit_list(&value.encode_utf16().collect::<Vec<_>>()));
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
        Err(error) => panic!("{pattern:?} {subject:?} {replacement:?}: {error}"),
    }
    text
}

#[test]
fn replace_timeouts_match_dotnet_digest_and_literals() {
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
    assert!(rows.len() >= 4, "timed replacement sample is too small");
    let mut canonical = String::new();
    for (case, row) in cases.iter().zip(rows) {
        let pattern = case["pattern"].as_str().unwrap();
        let subject = case["subject"].as_str().unwrap();
        let replacement = case["replacement"].as_str().unwrap();
        let count = i32::try_from(case["count"].as_i64().unwrap()).unwrap();
        let start = usize::try_from(case["start"].as_u64().unwrap()).unwrap();
        assert_eq!(row["pattern"], pattern);
        assert_eq!(row["subject"], subject);
        assert_eq!(row["replacement"], replacement);
        let actual = record(pattern, subject, replacement, count, start);
        let expected = row["text"].as_str().unwrap();
        assert_eq!(actual, expected, "pattern {pattern:?} subject {subject:?}");
        canonical.push_str(&actual);
    }
    let digest = format!("{:x}", Sha256::digest(canonical.as_bytes()));
    assert_eq!(digest, digest_file["digest"].as_str().unwrap());
}

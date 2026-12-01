// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The bytes and the texts come from `tools/yengine-values-oracle` on the
//! pinned `SendArrays` and `RecvArrays`. A row whose text starts with
//! `refused` is a stream that reader rejects. `lead` is a value written
//! before the arrays, on the same reference table.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use ferroan_scripting::{MigrateReader, migrate_text, read_migrate_arrays};
use sha2::{Digest, Sha256};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/yengine-values")
        .join(name)
}

fn decode_hex(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    assert!(bytes.len().is_multiple_of(2), "odd hex length");
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.chunks(2) {
        let hi = hex_digit(pair[0]);
        let lo = hex_digit(pair[1]);
        out.push((hi << 4) | lo);
    }
    out
}

fn hex_digit(byte: u8) -> u8 {
    match byte {
        b'0'..=b'9' => byte - b'0',
        b'a'..=b'f' => byte - b'a' + 10,
        b'A'..=b'F' => byte - b'A' + 10,
        _ => panic!("bad hex digit {byte}"),
    }
}

#[test]
fn migrate_bytes_match_the_pinned_reader() {
    let cases: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(fixture("cases.json")).unwrap()).unwrap();
    let digest: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(fixture("digest.json")).unwrap()).unwrap();
    assert_eq!(cases["runtime"].as_str(), Some("10.0.14"));
    assert_eq!(digest["runtime"].as_str(), Some("10.0.14"));
    assert_eq!(
        cases["pin"].as_str(),
        Some("41f18f983bb2bfc82e033fed410d361ba57d5aa4")
    );
    assert_eq!(cases["pin"], digest["pin"]);
    let rows = cases["cases"].as_array().unwrap();
    assert_eq!(digest["cases"].as_u64(), Some(rows.len() as u64));
    let mut joined = String::new();
    for row in rows {
        let bytes = decode_hex(row["bytes"].as_str().unwrap());
        let text = row["text"].as_str().unwrap();
        let lead = row
            .get("lead")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        if text.starts_with("refused") {
            assert!(decode(&bytes, lead).is_err(), "{}", row["name"]);
            joined.push_str(text);
            continue;
        }
        let arrays = decode(&bytes, lead).unwrap_or_else(|error| {
            panic!("{}: {error}", row["name"]);
        });
        let got = migrate_text(&arrays);
        assert_eq!(got, text, "{}", row["name"]);
        joined.push_str(&got);
    }
    let sum = Sha256::digest(joined.as_bytes());
    let hex: String = sum.iter().map(|byte| format!("{byte:02x}")).collect();
    assert_eq!(hex, digest["digest"].as_str().unwrap());
}

fn decode(
    bytes: &[u8],
    lead: u64,
) -> Result<ferroan_scripting::MigrateArrays, ferroan_scripting::Failure> {
    if lead == 0 {
        return read_migrate_arrays(bytes);
    }
    let mut reader = MigrateReader::new(bytes)?;
    for _ in 0..lead {
        reader.read_value()?;
    }
    reader.read_arrays()?;
    if reader.position() != bytes.len() {
        return Err(ferroan_scripting::Failure::Object("trailing".to_string()));
    }
    reader.into_arrays()
}

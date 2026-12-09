// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Fuzz finding F131: the "texture entry default" panic in
//! `crates/ferroan-types/src/texture.rs`.
//!
//! The fuzzer found it on 7 December 2026 against origin/main, when
//! `TextureEntry::from_bytes` of a buffer under 16 bytes returned an entry
//! with no default face and `apply_default` reached for that face with
//! `expect("texture entry default")` at texture.rs:655. The Q407 rewrite of
//! `ferroan-types` (c25be089, merged after the run) removed the expect and
//! made the no-default state first-class. These tests pin the current
//! behaviour with the finding's input; [Q415](../../../docs/found/Q415.md)
//! records the reproduction and the caller evidence.
//!
//! Expectation source: `findings/F131.net.json`, captured from the OpenMetaverse
//! build Tranquillity ships (NuGet UtopiaSkye.OpenMetaverse 1.2.9,
//! lib/net10.0, on .NET 10.0.114; the libopenmetaverse pin of
//! docs/REFERENCES.md). The capture records that
//! `new Primitive.TextureEntry(bytes, 0, length)` of the saved two bytes
//! constructs an entry with a null default face, no faces and an empty
//! `GetBytes`; that 16 bytes throw `IndexOutOfRangeException`; and that a
//! property setter on the null default throws `NullReferenceException`. The
//! digest covers the canonical text of every case in file order.

// Integration tests are a test crate; the production lints stay on the library.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::PathBuf;

use serde_json::Value;
use sha2::{Digest, Sha256};

use ferroan_types::{TextureEntry, TextureFaceSet};

const LIBOPENMETAVESE_PIN: &str = "a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b";

fn nibble(byte: u8) -> u8 {
    match byte {
        b'0'..=b'9' => byte - b'0',
        b'a'..=b'f' => byte - b'a' + 10,
        b'A'..=b'F' => byte - b'A' + 10,
        _ => panic!("bad hex {byte}"),
    }
}

fn finding(name: &str) -> Vec<u8> {
    let text = match name {
        "F131" => include_str!("findings/F131.hex"),
        _ => panic!("unknown finding {name}"),
    };
    let text = text.trim();
    let (pairs, rest) = text.as_bytes().as_chunks::<2>();
    assert!(rest.is_empty(), "{name} hex length");
    pairs
        .iter()
        .map(|pair| (nibble(pair[0]) << 4) | nibble(pair[1]))
        .collect()
}

fn hex_of(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The captured C# outcomes for the F131 input and its boundary probes.
///
/// Expectation source: `findings/F131.net.json` (see the module comment). The
/// digest covers the canonical per-case text in file order, so an edited
/// expectation fails here before any test reads it.
fn capture() -> Value {
    let value: Value =
        serde_json::from_str(include_str!("findings/F131.net.json")).expect("capture json");
    assert_eq!(
        value["runtime"].as_str(),
        Some(".NET 10.0.114, OpenMetaverse.dll 1.2.0.0")
    );
    assert_eq!(
        value["package"].as_str(),
        Some("NuGet UtopiaSkye.OpenMetaverse 1.2.9, lib/net10.0")
    );
    assert!(
        value["source"]
            .as_str()
            .expect("source")
            .contains(LIBOPENMETAVESE_PIN),
        "the capture names the libopenmetaverse pin"
    );
    let canonical = canonical_of(&value);
    let digest = format!("{:x}", Sha256::digest(canonical.as_bytes()));
    assert_eq!(
        value["digest"].as_str(),
        Some(digest.as_str()),
        "capture digest"
    );
    value
}

fn canonical_of(value: &Value) -> String {
    let mut canonical = String::new();
    let cases = value["cases"].as_array().expect("cases");
    for case in cases {
        canonical.push_str(case["finding"].as_str().expect("finding"));
        canonical.push('\n');
        if case["construct"].as_str() == Some("ok") {
            canonical.push_str("ok\n");
            if let Some(face0) = case.get("face0").and_then(Value::as_str) {
                canonical.push_str("face0=");
                canonical.push_str(face0);
                canonical.push('\n');
            } else {
                let default = match &case["default"] {
                    Value::Null => "null".to_owned(),
                    other => other.as_str().expect("default text").to_owned(),
                };
                canonical.push_str("default=");
                canonical.push_str(&default);
                canonical.push('\n');
                canonical.push_str("faces=");
                canonical.push_str(&case["faces"].as_u64().expect("faces").to_string());
                canonical.push('\n');
                canonical.push_str("again_hex=");
                canonical.push_str(case["again_hex"].as_str().expect("again_hex"));
                canonical.push('\n');
                canonical.push_str("again45_hex=");
                canonical.push_str(case["again45_hex"].as_str().expect("again45_hex"));
                canonical.push('\n');
            }
        } else {
            canonical.push_str("err\n");
            canonical.push_str(case["error"].as_str().expect("error"));
            canonical.push('\n');
        }
    }
    canonical
}

fn captured_case(name: &str) -> Value {
    let value = capture();
    let cases = value["cases"].as_array().expect("cases");
    cases
        .iter()
        .find(|case| case["finding"].as_str() == Some(name))
        .cloned()
        .unwrap_or_else(|| panic!("no captured case for {name}"))
}

#[test]
fn f131_short_entry_decodes_without_a_default_face() {
    // Expectation source: the capture's F131 case.
    let case = captured_case("F131");
    assert!(
        case["default"].is_null(),
        "the capture records a null default"
    );
    assert_eq!(case["faces"].as_u64(), Some(0));
    assert_eq!(case["again_hex"].as_str(), Some(""));
    assert_eq!(case["again45_hex"].as_str(), Some(""));

    let input = finding("F131");
    assert_eq!(input, vec![0xaa, 0xd5], "the finding's saved bytes");

    // The finding panicked in the first accessor below: the pre-Q407 decoder
    // returned an entry with no default face and `apply_default` reached for
    // it with `expect("texture entry default")`.
    let mut entry = TextureEntry::from_bytes(&input).expect("the capture constructs ok");
    entry.apply_default(&TextureFaceSet {
        glow: Some(0.5),
        ..TextureFaceSet::default()
    });
    // The rest of the generated test's sequence, kept so the whole
    // post-decode surface stays regression-tested.
    assert!(!entry.has_face(45));
    assert!(entry.face_view(usize::MAX - 45).is_none());
    assert!(entry.default_view().is_none());
    let again = entry.to_bytes();
    assert_eq!(
        hex_of(&again),
        case["again_hex"].as_str().expect("again_hex"),
        "the re-encode matches the capture"
    );
    assert!(again.is_empty());
}

#[test]
fn f131_capture_agrees_with_the_pinned_oracle_manifest() {
    // The manifest's `bytes/texture-short` case was generated at the pin by
    // tools/reference-oracle from the 8-zero-byte payload
    // fixtures/oracle/bytes/texture-short.bin. The capture's zeros-8 row
    // records the same input against the shipped DLL. The two agreeing ties
    // the capture to the pin-generated fixture.
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/oracle");
    let manifest: Value =
        serde_json::from_str(&fs::read_to_string(fixtures.join("manifest.json")).expect("read"))
            .expect("manifest json");
    assert_eq!(
        manifest["libopenmetaverse"].as_str(),
        Some(LIBOPENMETAVESE_PIN),
        "the manifest names the same pin as the capture"
    );
    let cases = manifest["cases"].as_array().expect("cases");
    let short = cases
        .iter()
        .find(|case| case["id"].as_str() == Some("bytes/texture-short"))
        .unwrap_or_else(|| panic!("no texture-short case"));
    assert_eq!(short["decoded"]["default"], Value::Null);
    assert_eq!(
        short["decoded"]["faces"].as_array().expect("faces").len(),
        0
    );
    assert_eq!(short["decoded"]["again_hex"].as_str(), Some(""));

    let case = captured_case("F131-zeros-8");
    assert!(case["default"].is_null());
    assert_eq!(case["faces"].as_u64(), Some(0));
    assert_eq!(case["again_hex"], short["decoded"]["again_hex"]);
}

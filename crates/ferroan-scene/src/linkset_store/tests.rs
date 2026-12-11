// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The Q600 recording and the store's own behaviour.
//!
//! Every fixture test here replays a recorded step against
//! [`LinksetStore`] and compares what the pin returned. Nothing is compared
//! against a Ferroan round trip: the expected return codes, byte accounts, key
//! lists, cost figures, password verdicts, JSON documents and JSON escapes are
//! the ones `tools/linkset-data-oracle` recorded from the pinned
//! `LinksetData.cs`, `LinksetDataEntry.CheckPassword` and
//! `LinksetDataEntry.GetCost`.

use std::path::PathBuf;

use serde_json::{Value, json};

use crate::linkset_store::{LINKSETDATA_MAX, LinksetStore, LinksetStoreEntry, code};
use crate::payloads::parse_linkset;
use crate::xml::{linkset_json, push_json_string};

/// The revision `docs/REFERENCES.md` pins for `OpenSim-Tranquillity`, read the
/// way `xtask/src/oracle_reference.rs` `row_revision` reads it. The
/// `OpenSim-Tranquillity-jolt` row does not match that prefix, and this is not
/// a Jolt recording: D157 keeps the five `cargo xtask jolt` oracles on Pin9 and
/// everything else, this fixture included, on Pin10. `LinksetData.cs` is
/// byte-identical at the two pins (git blob
/// `bedc85c3254ec682bd6e33be4df4ac9dd3a53da3`), so the row's "compiled Pin9
/// call" and this Pin10 recording are the same bytes.
fn pinned_revision() -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/REFERENCES.md");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("could not read {}: {error}", path.display()));
    for line in text.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with("| `OpenSim-Tranquillity`") {
            continue;
        }
        let bytes = trimmed.as_bytes();
        let mut index = 0;
        while index + 42 <= bytes.len() {
            if bytes[index] == b'`' && bytes[index + 41] == b'`' {
                let hash = &trimmed[index + 1..index + 41];
                if hash.len() == 40 && hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                    return hash.to_ascii_lowercase();
                }
            }
            index += 1;
        }
        panic!(
            "the OpenSim-Tranquillity row of {} names no 40-character revision",
            path.display()
        );
    }
    panic!("{} has no OpenSim-Tranquillity row", path.display());
}

/// The recording, with its header checked before any of it is believed.
///
/// `cargo xtask linkset-data verify` re-derives the fixture from the pin and
/// compares it, but it needs a clean pin checkout under `.scratch/oracle-sources`
/// and is not part of `cargo xtask check`, so on its own the default run would
/// take whatever `cases.json` holds. The header is what the recording says it
/// is: the pin it was made at, read back out of `docs/REFERENCES.md` rather
/// than written down a second time here.
fn fixture() -> Value {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/linkset-data/cases.json");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("could not read {}: {error}", path.display()));
    let fixture: Value = serde_json::from_str(&text)
        .unwrap_or_else(|error| panic!("{} is not the recording: {error}", path.display()));
    let pin = fixture["revision"]
        .as_str()
        .unwrap_or_else(|| panic!("{} names no revision", path.display()));
    assert_eq!(
        pin,
        pinned_revision(),
        "{} was recorded at {pin}, which docs/REFERENCES.md does not pin",
        path.display()
    );
    assert_eq!(
        fixture["linksetdata-max"].as_i64(),
        Some(i64::from(LINKSETDATA_MAX)),
        "{} does not record the pin's LINKSETDATA_MAX",
        path.display()
    );
    // The pin's key order is this process's culture, so the recording names it
    // rather than assuming one. An empty name is the invariant culture.
    assert!(
        fixture["culture"].is_string(),
        "{} does not name the culture its key order came from",
        path.display()
    );
    fixture
}

fn cases(fixture: &Value) -> Vec<&Value> {
    fixture["cases"]
        .as_array()
        .unwrap_or_else(|| panic!("the recording holds no cases"))
        .iter()
        .collect()
}

fn text<'a>(value: &'a Value, field: &str) -> &'a str {
    value[field]
        .as_str()
        .unwrap_or_else(|| panic!("step field {field} is not a string: {value}"))
}

fn count(value: &Value, field: &str) -> usize {
    let number = value[field]
        .as_i64()
        .unwrap_or_else(|| panic!("step field {field} is not a number: {value}"));
    assert!(number >= 0, "step field {field} is negative: {value}");
    usize::try_from(number).unwrap()
}

fn utf16_units(value: &str) -> i64 {
    i64::try_from(value.encode_utf16().count()).unwrap()
}

fn escaped(value: &str) -> String {
    let mut out = String::new();
    push_json_string(value, &mut out);
    out
}

// ------------------------------------------------------------------ the replay

/// One recorded step, answered from the store. The shape is the oracle's:
/// every field it logs is logged here, so a step the store answers differently
/// is a difference in the comparison below.
fn replay(store: &mut LinksetStore, step: &Value) -> Value {
    match text(step, "op") {
        "write" => {
            let ret =
                store.add_or_update_key(text(step, "key"), text(step, "value"), text(step, "pass"));
            let mut entry = account(store, json!({ "op": "write", "ret": ret }));
            entry["keys"] = json!(store.keys().collect::<Vec<_>>());
            entry
        }
        "read" => json!({
            "op": "read",
            "value": store.read_key(text(step, "key"), text(step, "pass")),
        }),
        "read-length" => json!({
            "op": "read-length",
            "length": utf16_units(store.read_key(text(step, "key"), text(step, "pass"))),
        }),
        "over-limit" => account(
            store,
            json!({ "op": "over-limit", "over": store.over_limit() }),
        ),
        "cost" => json!({
            "op": "cost",
            "cost": LinksetStoreEntry::cost(
                text(step, "key"),
                text(step, "value"),
                text(step, "password"),
            ),
        }),
        "check-password" => json!({
            "op": "check-password",
            "ok": LinksetStoreEntry::check_password(
                text(step, "password"),
                text(step, "pass"),
            ),
        }),
        "escape" => json!({ "op": "escape", "escaped": escaped(text(step, "text")) }),
        "json" => {
            // The pin logs its document twice: once in its own cultural key
            // order and once re-serialised with `StringComparer.Ordinal`, which
            // is the order this store already holds its keys in. Both are the
            // same text here. [`normalise`] rewrites only the first, so the
            // second reaches [`the_recorded_steps_match_the_pin`] and
            // [`ferroan_writes_the_same_document_as_the_pin`] as bytes.
            let document = linkset_json(&store.to_payload());
            let ordinal = document.as_deref().map(str::to_owned);
            let reloaded = ordinal.as_deref().map(reload);
            json!({
                "op": "json",
                "document": document,
                "ordinal": ordinal,
                "reload": reloaded,
            })
        }
        "json-length" => {
            let blob = linkset_json(&store.to_payload());
            json!({
                "op": "json-length",
                "length": blob.as_deref().map_or(-1, utf16_units),
            })
        }
        "json-reload" => {
            let blob = linkset_json(&store.to_payload());
            json!({
                "op": "json-reload",
                "length": blob.as_deref().map_or(-1, utf16_units),
                "reload": blob.as_deref().map(reload_account),
            })
        }
        "order" => json!({ "op": "order", "keys": store.keys().collect::<Vec<_>>() }),
        "fill" => fill(store, step),
        other => panic!("the recording holds a step this store does not answer: {other}"),
    }
}

fn fill(store: &mut LinksetStore, step: &Value) -> Value {
    let prefix = text(step, "prefix").to_owned();
    let total = count(step, "count");
    let bytes = count(step, "bytes");
    let character = text(step, "char");
    let pass = text(step, "pass");
    let filler = character
        .chars()
        .next()
        .unwrap_or_else(|| panic!("a fill step names no character: {step}"));
    let mut codes: Vec<String> = Vec::with_capacity(total);
    for index in 0..total {
        let mut key = prefix.clone();
        key.push_str(&index.to_string());
        let value = filler.to_string().repeat(bytes);
        codes.push(store.add_or_update_key(&key, &value, pass).to_string());
    }
    json!({
        "op": "fill",
        "rets": codes.join(","),
        "bytes_used": store.bytes_used(),
        "bytes_free": store.bytes_free(),
    })
}

fn account(store: &LinksetStore, mut entry: Value) -> Value {
    let Value::Object(map) = &mut entry else {
        panic!("an account entry is not an object");
    };
    map.insert("bytes_used".to_owned(), json!(store.bytes_used()));
    map.insert("bytes_free".to_owned(), json!(store.bytes_free()));
    entry
}

/// What the pin's own later read sees of a serialized document:
/// `DeserializeLinksetData` 69–115, through the parser this row already had.
fn reload(blob: &str) -> Value {
    let Some(parsed) = parse_linkset(blob) else {
        return json!({ "failed": true });
    };
    let entries = parsed
        .entries
        .unwrap_or_default()
        .iter()
        .map(|entry| {
            json!({
                "key": entry.key,
                "value": entry.value,
                "password": entry.password,
            })
        })
        .collect::<Vec<_>>();
    json!({
        "bytes_used": parsed.bytes_used,
        "bytes_free": parsed.bytes_free,
        "entries": entries,
    })
}

/// The same verdict for the two stores that ran past `LINKSETDATA_MAX`, whose
/// document is over 131 KiB and is recorded as its length and its account
/// rather than whole. The pin's own later read answers `failed` for a document
/// whose `Data` is null, which no store this row builds can produce.
fn reload_account(blob: &str) -> Value {
    let Some(parsed) = parse_linkset(blob) else {
        return json!({ "failed": true });
    };
    let Some(entries) = parsed.entries.as_ref() else {
        return json!({ "failed": true });
    };
    json!({
        "bytes_used": parsed.bytes_used,
        "bytes_free": parsed.bytes_free,
        "count": entries.len(),
    })
}

/// Put both sides of a log comparison in one order.
///
/// The pin holds its keys in a `SortedList`, whose comparer is
/// `Comparer<string>.Default` and therefore culture-sensitive. Ferroan holds
/// them in a `BTreeMap`, ordinally. For every key in the recording but the
/// four control characters below the two orders differ and the membership is
/// the same (`docs/found/Q600.md`), so the key lists are sorted here and a
/// recorded document is rewritten through the parser and the writer, which
/// sorts ordinally too. `the_recorded_key_order_is_the_pins_and_not_ordinals`
/// holds the two orders apart instead of letting this hide them, and
/// [`ferroan_writes_the_same_document_as_the_pin`] compares the bytes of the
/// `ordinal` field, which [`normalise`] leaves alone.
///
/// Under the invariant culture the pin's comparer treats U+001C, U+001D, U+001E
/// and U+001F as equal to one another, so its `SortedList` holds one entry for
/// keys built from them while this store holds four. No recorded case writes
/// two of them, and the one that writes U+001C alone is a single key on both
/// sides; the divergence is measured and recorded, not reproduced, because
/// nothing depends on it.
fn normalise(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for (name, child) in map.iter_mut() {
                match name.as_str() {
                    "keys" => {
                        if let Some(items) = child.as_array_mut() {
                            items.sort_by_key(|item| item.as_str().unwrap_or_default().to_owned());
                        }
                    }
                    "document" => {
                        if let Some(text) = child.as_str()
                            && let Some(parsed) = parse_linkset(text)
                        {
                            *child = json!(linkset_json(&parsed));
                        }
                    }
                    _ => {}
                }
                normalise(child);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(normalise),
        _ => {}
    }
}

// ------------------------------------------------------- the recording, replayed

/// Every recorded step, answered from the store and compared field by field.
#[test]
fn the_recorded_steps_match_the_pin() {
    let fixture = fixture();
    for case in cases(&fixture) {
        let name = text(case, "name");
        let mut store = LinksetStore::new();
        let mut log = Vec::new();
        for step in case["steps"]
            .as_array()
            .unwrap_or_else(|| panic!("case {name} holds no steps"))
        {
            log.push(replay(&mut store, step));
        }
        let mut expected = case["log"].clone();
        let mut got = Value::Array(log);
        normalise(&mut expected);
        normalise(&mut got);
        assert_eq!(got, expected, "case {name} does not match the recording");
    }
}

/// The JSON a later read sees is the blob the parser already accepts. Every
/// document the store produces is fed through the crate's own `parse_linkset`,
/// and the result has to be the account and the entries the store held. What
/// the pin's own `DeserializeLinksetData` made of the same document is
/// recorded in each `json` step's `reload` field and
/// [`the_recorded_steps_match_the_pin`] compares that field, so what this test
/// adds is that the parser reads the store's bytes back into the store.
#[test]
fn the_pinned_blob_is_the_blob_the_existing_parser_accepts() {
    let fixture = fixture();
    let mut documents = 0usize;
    for case in cases(&fixture) {
        let name = text(case, "name");
        let mut store = LinksetStore::new();
        for step in case["steps"]
            .as_array()
            .unwrap_or_else(|| panic!("case {name} holds no steps"))
        {
            replay(&mut store, step);
            if text(step, "op") != "json" {
                continue;
            }
            let written = linkset_json(&store.to_payload());
            let Some(blob) = written.as_deref() else {
                // An empty store: the pin's `SerializeLinksetData` answers null
                // and so does the writer this store feeds.
                continue;
            };
            documents += 1;
            let parsed = parse_linkset(blob)
                .unwrap_or_else(|| panic!("case {name}: the parser refused the store's blob"));
            assert_eq!(
                parsed.bytes_used,
                store.bytes_used(),
                "case {name}: BytesUsed"
            );
            assert_eq!(
                parsed.bytes_free,
                store.bytes_free(),
                "case {name}: BytesFree"
            );
            let entries = parsed.entries.unwrap_or_default();
            assert_eq!(
                entries.len(),
                store.keys().count(),
                "case {name}: the parsed entry count is not the store's"
            );
            for entry in &entries {
                let (value, password) = store.get(&entry.key).unwrap_or_else(|| {
                    panic!(
                        "case {name}: the parser read a key the store does not hold: {}",
                        entry.key
                    )
                });
                assert_eq!(
                    entry.value.as_deref(),
                    Some(value),
                    "case {name}: the value of {}",
                    entry.key
                );
                assert_eq!(
                    entry.password.as_deref(),
                    Some(password),
                    "case {name}: the password of {}",
                    entry.key
                );
            }
        }
    }
    assert!(documents > 0, "the recording holds no document to parse");
}

/// Ferroan's writer and the pin's writer produce the same document.
///
/// The pin logs each document twice. Its `document` field is in its own
/// cultural key order, which differs from this store's ordinal one, so it is
/// compared as the parser reads them. Its `ordinal` field is the same entries
/// re-serialised with `StringComparer.Ordinal`, and that is compared byte for
/// byte for every document in the recording: it fixes the escaping, the
/// property order, the member names and the separators without either side
/// going through the writer under test. A recording whose documents were all
/// single-key would fix the escaping and nothing else, so the test counts the
/// multi-entry ones and requires some.
#[test]
fn ferroan_writes_the_same_document_as_the_pin() {
    let fixture = fixture();
    let mut compared = 0usize;
    let mut multi_entry = 0usize;
    for case in cases(&fixture) {
        let name = text(case, "name");
        let mut store = LinksetStore::new();
        let steps = case["steps"].as_array().unwrap();
        let log = case["log"].as_array().unwrap();
        for (step, recorded) in steps.iter().zip(log) {
            replay(&mut store, step);
            if text(step, "op") != "json" {
                continue;
            }
            let written = linkset_json(&store.to_payload());
            let Some(pinned_ordinal) = recorded["ordinal"].as_str() else {
                // An empty store: the pin's `SerializeLinksetData` answers null.
                assert!(
                    written.is_none(),
                    "case {name}: the store wrote a document for an empty store"
                );
                continue;
            };
            compared += 1;
            let Some(blob) = written.as_deref() else {
                panic!("case {name}: the pin logged a document and the store wrote none");
            };
            assert_eq!(
                blob, pinned_ordinal,
                "case {name}: the ordinal document is not the pin's bytes"
            );
            if store.keys().count() > 1 {
                multi_entry += 1;
            }
            let mine = parse_linkset(blob)
                .unwrap_or_else(|| panic!("case {name}: Ferroan's blob does not parse"));
            let Some(pinned) = recorded["document"].as_str() else {
                panic!("case {name}: the pin logged an ordinal and no document");
            };
            let theirs = parse_linkset(pinned)
                .unwrap_or_else(|| panic!("case {name}: the pin's blob does not parse"));
            assert_eq!(
                mine, theirs,
                "case {name}: the two documents are not the same store"
            );
        }
    }
    assert!(compared > 0, "the recording holds no document");
    assert!(
        multi_entry > 0,
        "every recorded document holds one key, so no byte comparison covered \
         more than one entry"
    );
}

/// The escapes are the pin's, character for character. Each recorded string is
/// what `JsonSerializer` wrote for it, and [`push_json_string`] is the writer
/// the store's document goes through.
#[test]
fn the_pinned_escaping_is_the_escaping_ferroan_writes() {
    let fixture = fixture();
    let mut checked = 0usize;
    for case in cases(&fixture) {
        let name = text(case, "name");
        let steps = case["steps"].as_array().unwrap();
        let log = case["log"].as_array().unwrap();
        for (step, recorded) in steps.iter().zip(log) {
            if text(step, "op") != "escape" {
                continue;
            }
            checked += 1;
            assert_eq!(
                recorded["escaped"].as_str(),
                Some(escaped(text(step, "text"))).as_deref(),
                "case {name}: the escape of {} does not match the pin",
                text(step, "text")
            );
        }
    }
    assert!(checked > 0, "the recording holds no escape");
}

/// The two key orders, held apart. Every step that lists keys records the
/// pin's order and this store answers its own, so the comparison below sees
/// the divergence on every write of every case rather than on one. The two
/// lists have to hold the same keys — the difference is the order, and only
/// the order — and at least one step has to differ, or
/// the finding `docs/found/Q600.md` records would no longer be
/// measured by anything.
#[test]
fn the_recorded_key_order_is_the_pins_and_not_ordinals() {
    let fixture = fixture();
    let mut compared = 0usize;
    let mut diverged = 0usize;
    for case in cases(&fixture) {
        let name = text(case, "name");
        let mut store = LinksetStore::new();
        let steps = case["steps"].as_array().unwrap();
        let log = case["log"].as_array().unwrap();
        assert_eq!(
            steps.len(),
            log.len(),
            "case {name}: the steps and the log disagree"
        );
        for (step, recorded) in steps.iter().zip(log) {
            let replayed = replay(&mut store, step);
            let Some(pinned) = recorded["keys"].as_array() else {
                continue;
            };
            let Some(mine) = replayed["keys"].as_array() else {
                continue;
            };
            compared += 1;
            let pinned_keys: Vec<String> = pinned
                .iter()
                .map(|key| key.as_str().unwrap_or_default().to_owned())
                .collect();
            let mut ordinal: Vec<String> = mine
                .iter()
                .map(|key| key.as_str().unwrap_or_default().to_owned())
                .collect();
            let mut pinned_sorted = pinned_keys.clone();
            ordinal.sort();
            pinned_sorted.sort();
            assert_eq!(
                ordinal, pinned_sorted,
                "case {name}: the two orders are not the same keys"
            );
            if pinned_keys != ordinal {
                diverged += 1;
            }
        }
    }
    assert!(compared > 0, "the recording lists no keys at all");
    assert!(
        diverged > 0,
        "every recorded key order is ordinal, so the cultural-versus-ordinal \
         divergence docs/found/Q600.md records is no longer measured"
    );
}

// ------------------------------------------------------------- the store itself

/// `AddOrUpdateLinksetDataKey` on a fresh store: the entry is charged its UTF-8
/// cost and answers 0, and an empty password costs nothing.
#[test]
fn a_new_key_is_charged_its_utf8_cost() {
    let mut store = LinksetStore::new();
    assert_eq!(store.bytes_used(), 0);
    assert_eq!(store.bytes_free(), LINKSETDATA_MAX);
    assert!(!store.over_limit());
    assert_eq!(store.read_key("alpha", ""), "");
    assert_eq!(store.add_or_update_key("alpha", "one", ""), code::OK);
    assert_eq!(store.bytes_used(), 8, "5 bytes of key and 3 of value");
    assert_eq!(store.bytes_free(), LINKSETDATA_MAX - 8);
    assert_eq!(store.keys().collect::<Vec<_>>(), ["alpha"]);
    assert_eq!(store.read_key("alpha", ""), "one");
    // An empty stored password accepts any supplied pass, including one that
    // is not empty: the comment above CheckPassword 419–420 describes the
    // opposite and the code is what a script observes.
    assert_eq!(store.read_key("alpha", "not-the-password"), "one");
    assert_eq!(
        store.get("alpha"),
        Some(("one", "")),
        "the stored password stays the empty one"
    );
}

/// The multibyte cost: `GetCost` counts UTF-8 bytes, not characters, and a
/// value that is only whitespace is not charged.
#[test]
fn the_cost_counts_utf8_bytes_and_skips_a_blank_value() {
    assert_eq!(LinksetStoreEntry::cost("é", "日本語", ""), 11);
    assert_eq!(LinksetStoreEntry::cost("🦊", "🦊", ""), 8);
    assert_eq!(LinksetStoreEntry::cost("k", "", ""), 1);
    assert_eq!(LinksetStoreEntry::cost("k", " ", ""), 1);
    assert_eq!(LinksetStoreEntry::cost("k", "\u{00a0}", ""), 1);
    assert_eq!(LinksetStoreEntry::cost("k", "v", ""), 2);
}

/// The 32-byte password floor, on both sides of it, measured in UTF-8 bytes.
#[test]
fn the_password_floor_is_thirty_two_bytes() {
    for length in [1, 3, 31, 32] {
        let password = "p".repeat(length);
        assert_eq!(
            LinksetStoreEntry::cost("k", "v", &password),
            34,
            "a {length}-byte password is under the floor"
        );
    }
    assert_eq!(LinksetStoreEntry::cost("k", "v", &"p".repeat(33)), 35);
    assert_eq!(LinksetStoreEntry::cost("k", "v", &"p".repeat(40)), 42);
    // A whitespace password is not an empty one, so it is charged: the floor
    // test is `IsNullOrEmpty`, not `IsNullOrWhiteSpace`.
    assert_eq!(LinksetStoreEntry::cost("k", "v", " "), 34);
    assert_eq!(LinksetStoreEntry::cost("k", "v", "\u{00a0}"), 34);
    // And a 32-byte password carrying a two-byte character is 34 bytes.
    assert_eq!(
        LinksetStoreEntry::cost("k", "v", &format!("{}é", "p".repeat(32))),
        36
    );
}

/// A blank key costs nothing and is refused with 2, which is the code the doc
/// comment above the method does not give: it says −1 for protected data and
/// −1 for a blank key, and the code answers 2.
#[test]
fn a_blank_key_is_refused_with_two_and_cost_nothing() {
    for key in ["", " ", "\t\n", "\u{00a0}", "\u{2003}\u{3000}", "\u{000b}"] {
        assert_eq!(LinksetStoreEntry::cost(key, "v", ""), 0, "cost of {key:?}");
    }
    let mut store = LinksetStore::new();
    for key in ["", " ", "\t\n", "\u{00a0}", "\u{2003}\u{3000}", "\u{000b}"] {
        assert_eq!(
            store.add_or_update_key(key, "v", ""),
            code::NO_UPDATE,
            "write of {key:?}"
        );
    }
    // A zero-width space is not Unicode whitespace, so the key is held.
    assert_eq!(store.add_or_update_key("k\u{200b}", "v", ""), code::OK);
    assert_eq!(store.bytes_used(), 5, "4 bytes of key and 1 of value");
    assert_eq!(store.keys().collect::<Vec<_>>(), ["k\u{200b}"]);
    // A trailing space is not blank either.
    assert_eq!(store.add_or_update_key("k ", "v", ""), code::OK);
    assert_eq!(store.bytes_used(), 8);
}

/// The full-store test runs before the blank-key test, so a store at the cap
/// answers 1 to a blank key and not 2.
#[test]
fn the_full_store_test_runs_before_the_blank_key_test() {
    let mut store = LinksetStore::new();
    store.add_or_update_key("fill", &"x".repeat(LINKSETDATA_MAX as usize - 4), "");
    assert_eq!(store.bytes_used(), LINKSETDATA_MAX);
    assert_eq!(store.bytes_free(), 0);
    assert!(store.over_limit());
    assert_eq!(store.add_or_update_key("", "v", ""), code::NO_MEMORY);
    assert_eq!(store.add_or_update_key(" ", "v", ""), code::NO_MEMORY);
    assert_eq!(store.add_or_update_key("new", "v", ""), code::NO_MEMORY);
    assert_eq!(store.keys().collect::<Vec<_>>(), ["fill"]);
}

/// TB224, section 5 item 6 of the plan, decided by the maintainer on
/// 10 December 2026: match the pin. A write that still sees a positive
/// `BytesFree` is stored and carries the account past the maximum, and a later
/// write of that key is refused because the limit is tested before the old cost
/// is removed — even when the later write would shrink it.
#[test]
fn one_write_passes_the_maximum_and_a_later_shrinking_write_is_refused() {
    let mut store = LinksetStore::new();
    // Key "b0" is 2 bytes, so a 131069-byte value leaves exactly one free.
    assert_eq!(
        store.add_or_update_key("b0", &"x".repeat(131_069), ""),
        code::OK
    );
    assert_eq!(store.bytes_used(), 131_071);
    assert_eq!(store.bytes_free(), 1);
    assert!(!store.over_limit(), "one byte free is still free");
    // The limit test passes, the entry is stored, and the account is clamped.
    assert_eq!(store.add_or_update_key("z", "v", ""), code::OK);
    assert_eq!(store.bytes_used(), 131_073, "past LINKSETDATA_MAX");
    assert_eq!(
        store.bytes_free(),
        0,
        "BytesFree is clamped, BytesUsed is not"
    );
    assert!(store.over_limit());
    // The shrinking update of the key that caused it is refused.
    assert_eq!(store.add_or_update_key("b0", "s", ""), code::NO_MEMORY);
    assert_eq!(store.bytes_used(), 131_073);
    assert_eq!(store.read_key("b0", "").len(), 131_069);
    assert_eq!(store.read_key("z", ""), "v");
    // And the blank key is refused with 1, not 2.
    assert_eq!(store.add_or_update_key("", "v", ""), code::NO_MEMORY);
}

/// A whole store filled past the maximum: the first writes answer 0 until the
/// account is clamped at 0, and every write after that answers 1.
#[test]
fn a_full_store_refuses_every_later_write() {
    let mut store = LinksetStore::new();
    let mut codes = Vec::new();
    for index in 0..140usize {
        let key = format!("k{index}");
        codes.push(store.add_or_update_key(&key, &"x".repeat(1_000), ""));
    }
    assert_eq!(codes.iter().filter(|code| **code == code::OK).count(), 131);
    assert_eq!(
        codes
            .iter()
            .filter(|code| **code == code::NO_MEMORY)
            .count(),
        9
    );
    assert_eq!(codes[130], code::OK, "the write that passed the cap");
    assert_eq!(codes[131], code::NO_MEMORY);
    assert_eq!(store.bytes_used(), 131_414);
    assert_eq!(store.bytes_free(), 0);
    assert_eq!(store.keys().count(), 131);
    assert_eq!(store.add_or_update_key("k0", "s", ""), code::NO_MEMORY);
    assert_eq!(
        store.read_key("k139", ""),
        "",
        "the refused write stored nothing"
    );
}

/// The stored password is tested before the value, so a write that changes
/// neither answers −1 under a wrong pass and 2 under the right one. An
/// unchanged value does not store the new password either.
#[test]
fn the_password_is_tested_before_the_value() {
    let mut store = LinksetStore::new();
    assert_eq!(store.add_or_update_key("k", "v", "p"), code::OK);
    assert_eq!(store.bytes_used(), 34, "1 + 1 + the 32-byte floor");
    assert_eq!(store.add_or_update_key("k", "v", "p"), code::NO_UPDATE);
    assert_eq!(store.add_or_update_key("k", "v", ""), code::PROTECTED);
    assert_eq!(store.add_or_update_key("k", "w", ""), code::PROTECTED);
    assert_eq!(store.read_key("k", "p"), "v");
    assert_eq!(store.read_key("k", ""), "");
    assert_eq!(store.add_or_update_key("k", "w", "p"), code::OK);
    assert_eq!(store.read_key("k", "p"), "w");
    assert_eq!(store.read_key("k", ""), "");
    assert_eq!(
        store.bytes_used(),
        34,
        "the account is unchanged by an update"
    );
}

/// A stored password is immutable: the supplied pass has to match it, and the
/// new entry is built from that same pass. The only transition is from an empty
/// stored password, and the old cost is charged against the old entry.
#[test]
fn a_stored_password_cannot_be_changed_without_knowing_it() {
    let mut store = LinksetStore::new();
    assert_eq!(store.add_or_update_key("k", "v", ""), code::OK);
    assert_eq!(store.bytes_used(), 2);
    let long = "a".repeat(40);
    assert_eq!(store.add_or_update_key("k", "v2", &long), code::OK);
    assert_eq!(store.bytes_used(), 43, "the old 2 bytes out, 1 + 2 + 40 in");
    assert_eq!(store.read_key("k", ""), "");
    assert_eq!(store.read_key("k", &long), "v2");
    assert_eq!(store.add_or_update_key("k", "v3", "other"), code::PROTECTED);
    assert_eq!(store.add_or_update_key("k", "v2", &long), code::NO_UPDATE);
    assert_eq!(store.read_key("k", &long), "v2");
    assert_eq!(store.bytes_used(), 43);
}

/// `CheckPassword` is ordinal and exact: a different case, a trailing space and
/// an empty supplied pass against a stored password all refuse.
#[test]
fn the_password_comparison_is_ordinal_and_exact() {
    assert!(LinksetStoreEntry::check_password("", ""));
    assert!(LinksetStoreEntry::check_password("", "anything"));
    assert!(!LinksetStoreEntry::check_password("p", ""));
    assert!(LinksetStoreEntry::check_password("p", "p"));
    assert!(!LinksetStoreEntry::check_password("p", "P"));
    assert!(!LinksetStoreEntry::check_password("p", "p "));
    assert!(!LinksetStoreEntry::check_password("p", " pp"));
}

/// `ReadLinksetData` answers the empty string for an empty store, for a missing
/// key and for a password that does not match, and the stored value otherwise.
/// An empty value is storable and reads back as the empty string.
#[test]
fn a_read_answers_the_empty_string_three_ways() {
    let mut store = LinksetStore::new();
    assert_eq!(store.read_key("nope", ""), "");
    assert_eq!(store.add_or_update_key("a", "", ""), code::OK);
    assert_eq!(store.bytes_used(), 1, "a blank value is not charged");
    assert_eq!(store.read_key("a", ""), "");
    assert_eq!(store.read_key("nope", ""), "");
    assert_eq!(store.add_or_update_key("a", "", ""), code::NO_UPDATE);
    assert_eq!(store.add_or_update_key("a", " ", ""), code::OK);
    assert_eq!(store.bytes_used(), 1);
    assert_eq!(store.read_key("a", ""), " ");
    assert_eq!(store.add_or_update_key("b", "1", "p"), code::OK);
    assert_eq!(store.read_key("b", ""), "");
    assert_eq!(store.read_key("b", "p"), "1");
}

/// `LinksetDataAccountingDelta` recomputes `BytesFree` from `BytesUsed` and
/// clamps only that, so an update that shrinks an entry gives the space back
/// while the store is under the cap.
#[test]
fn a_shrinking_update_gives_the_space_back() {
    let mut store = LinksetStore::new();
    assert_eq!(
        store.add_or_update_key("k", &"x".repeat(1_000), ""),
        code::OK
    );
    assert_eq!(
        store.bytes_used(),
        1_001,
        "one byte of key and 1000 of value"
    );
    assert_eq!(store.add_or_update_key("k", "s", ""), code::OK);
    assert_eq!(store.bytes_used(), 2);
    assert_eq!(store.bytes_free(), LINKSETDATA_MAX - 2);
    assert!(!store.over_limit());
    // A growing update is charged for the new entry once the old has left.
    assert_eq!(store.add_or_update_key("k", &"x".repeat(50), ""), code::OK);
    assert_eq!(store.bytes_used(), 51);
    assert_eq!(store.add_or_update_key("k", &"x".repeat(10), ""), code::OK);
    assert_eq!(store.bytes_used(), 11);
}

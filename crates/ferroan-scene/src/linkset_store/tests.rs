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

use ferroan_regex::MatchError;
use serde_json::{Value, json};

use crate::linkset_store::{
    LINKSETDATA_MAX, LinksetStore, LinksetStoreEntry, MultiDelete, code, delete,
};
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

/// A recorded integer that may be negative: `start` reaches `int.MinValue` and
/// `count` reaches −1 in the recording, and `count` above refuses a negative
/// number.
fn signed(value: &Value, field: &str) -> i32 {
    let number = value[field]
        .as_i64()
        .unwrap_or_else(|| panic!("step field {field} is not a number: {value}"));
    i32::try_from(number).unwrap_or_else(|_| panic!("step field {field} is out of i32: {value}"))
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

        // Q601. `clear` and `delete` answer nothing but the account, which is
        // what the pin's `Accounted` records; the three pattern steps record the
        // array or count they answer, or the throw they raised.
        "clear" => {
            store.clear();
            let mut entry = account(store, json!({ "op": "clear" }));
            entry["keys"] = json!(store.keys().collect::<Vec<_>>());
            entry
        }
        "delete" => {
            let ret = store.delete_key(text(step, "key"), text(step, "pass"));
            let mut entry = account(store, json!({ "op": "delete", "ret": ret }));
            entry["keys"] = json!(store.keys().collect::<Vec<_>>());
            entry
        }
        "sub-list" => json!({
            "op": "sub-list",
            "keys": store.sub_list(signed(step, "start"), signed(step, "count")),
        }),
        "find" => {
            let outcome = store.find_keys(
                text(step, "pattern"),
                signed(step, "start"),
                signed(step, "count"),
            );
            let mut entry = json!({ "op": "find" });
            match outcome {
                Ok(keys) => entry["keys"] = json!(keys),
                Err(error) => throw(&error, &mut entry),
            }
            entry
        }
        "count-matches" => {
            let outcome = store.count_matches(text(step, "pattern"));
            let mut entry = json!({ "op": "count-matches" });
            match outcome {
                Ok(count) => entry["count"] = json!(count),
                Err(error) => throw(&error, &mut entry),
            }
            entry
        }
        "multi-delete" => {
            let outcome = store.multi_delete(text(step, "pattern"), text(step, "pass"));
            let mut entry = json!({ "op": "multi-delete" });
            match outcome {
                Ok(out) => {
                    entry["deleted_keys"] = json!(out.keys);
                    entry["deleted"] = json!(out.deleted);
                    entry["not_deleted"] = json!(out.not_deleted);
                }
                Err(error) => throw(&error, &mut entry),
            }
            // The account and the surviving keys are recorded even when the call
            // threw, which is how a pattern the pin refuses is shown to have
            // deleted nothing.
            entry["bytes_used"] = json!(store.bytes_used());
            entry["bytes_free"] = json!(store.bytes_free());
            entry["keys"] = json!(store.keys().collect::<Vec<_>>());
            entry
        }
        other => panic!("the recording holds a step this store does not answer: {other}"),
    }
}

/// The type name and message a pattern step records when the pin threw.
///
/// The pin's three pattern methods build `new Regex(pattern,
/// RegexOptions.CultureInvariant)`, and a pattern it refuses raises
/// `RegexParseException` from that constructor before any key is read. The
/// fixture records the type's full name beside the message, so the mapping below
/// is checked against the recording by
/// [`the_recorded_pattern_throws_are_the_pins`] rather than assumed here.
///
/// The last two arms have no counterpart in the recording and no counterpart in
/// .NET: they are Ferroan's own refusals, and a recorded step that ever produced
/// one would fail that test.
fn throw_parts(error: &MatchError) -> (String, String) {
    match error {
        MatchError::Invalid { message } => (
            "System.Text.RegularExpressions.RegexParseException".to_owned(),
            message.clone(),
        ),
        MatchError::Timeout { message } => (
            "System.Text.RegularExpressions.RegexMatchTimeoutException".to_owned(),
            message.clone(),
        ),
        MatchError::Argument { message } => (
            "System.ArgumentOutOfRangeException".to_owned(),
            message.clone(),
        ),
        MatchError::Limit { id } => (
            format!("ferroan-limit:{id}"),
            "a Ferroan bound, not a .NET refusal".to_owned(),
        ),
        MatchError::Unsupported => (
            "ferroan-unsupported".to_owned(),
            "a pattern this engine does not match".to_owned(),
        ),
    }
}

fn throw(error: &MatchError, entry: &mut Value) {
    let (kind, message) = throw_parts(error);
    entry["error"] = json!(kind);
    entry["message"] = json!(message);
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
                    // `keys` is the store's own list and `deleted_keys` is what
                    // `LinksetDataMultiDelete` returned. Both come out of the
                    // pin's cultural `SortedList` order and out of this store's
                    // ordinal one, so both are compared as sets and the order
                    // each side really produced is checked apart from this.
                    "keys" | "deleted_keys" => {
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
            // A `sub-list` or `find` step's `keys` is a window of the store's
            // list, not the list, so it is not compared here. Its order is
            // checked by `the_windowed_arrays_compare_exactly_where_the_two_
            // orders_agree`, over the case whose two orders agree.
            if matches!(text(step, "op"), "sub-list" | "find") {
                continue;
            }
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

// ---------------------------------------------------------------- Q601

/// The five lowercase keys `find-window` records, in the order the pin listed
/// them and in the order this store holds them, which for those five are one
/// order.
fn window_store() -> LinksetStore {
    let mut store = LinksetStore::new();
    for (key, value) in [
        ("alpha", "1"),
        ("beta", "2"),
        ("gamma", "3"),
        ("delta", "4"),
        ("zeta", "5"),
    ] {
        assert_eq!(store.add_or_update_key(key, value, ""), code::OK);
    }
    store
}

/// The eight mixed-case keys `find-and-list` records, whose two orders differ.
fn order_store() -> LinksetStore {
    let mut store = LinksetStore::new();
    for (key, value) in [
        ("zeta", "1"),
        ("Alpha", "2"),
        ("beta", "3"),
        ("é", "4"),
        ("K0", "5"),
        ("k0", "6"),
        ("a-b", "7"),
        ("a_b", "8"),
    ] {
        assert_eq!(store.add_or_update_key(key, value, ""), code::OK);
    }
    store
}

/// Every pattern step the recording threw on threw the pin's own exception.
///
/// The row says a bad pattern "throws from `Regex`", and the recording holds
/// what it throws: `System.Text.RegularExpressions.RegexParseException`, from
/// `new Regex(pattern, RegexOptions.CultureInvariant)` at 208, 257 and 280, with
/// the parser's own offset and text. A Ferroan bound or a construct this engine
/// refuses would carry a different type name and fail here, because
/// [`throw_parts`] maps those to names .NET does not raise.
#[test]
fn the_recorded_pattern_throws_are_the_pins() {
    let fixture = fixture();
    let mut checked = 0usize;
    let mut patterns: Vec<&str> = Vec::new();
    for case in cases(&fixture) {
        let name = text(case, "name");
        for recorded in case["log"].as_array().unwrap() {
            let Some(kind) = recorded["error"].as_str() else {
                continue;
            };
            checked += 1;
            assert_eq!(
                kind,
                "System.Text.RegularExpressions.RegexParseException",
                "case {name}: step {} threw {kind}, which is not what the pin's Regex constructor raises",
                text(recorded, "op")
            );
            let message = text(recorded, "message");
            assert!(
                message.starts_with("Invalid pattern '"),
                "case {name}: {message} is not a RegexParseException message"
            );
            patterns.push(message);
        }
    }
    // Five: `(bad` and `[` from `find_keys` and `count_matches`, `(bad` from an
    // empty store's `find_keys`, and `(bad` from `multi_delete`.
    assert!(
        checked >= 5,
        "the recording holds {checked} pattern throws, too few to prove the type"
    );
    // Both of the row's two bad patterns, from all three methods that build one.
    for expected in [
        "Invalid pattern '(bad' at offset 4. Not enough )'s.",
        "Invalid pattern '[' at offset 1. Unterminated [] set.",
    ] {
        assert!(
            patterns.contains(&expected),
            "the recording holds no {expected:?}"
        );
    }
}

/// Find, list and count answer the same keys for the same pattern.
///
/// The row's claim is about the three methods agreeing, so this replays every
/// case through a real [`LinksetStore`] instead of reading the recording across
/// itself: at each whole-list `find` step, the store's own answer is counted and
/// compared with the store's own [`LinksetStore::count_matches`] for the same
/// pattern at the same state. A count that walked the values, or a find that
/// stopped at the first match, or one that matched the whole key against the
/// pattern instead of a substring, would disagree here — and so would a store
/// whose find and count disagree with each other while each still answered its
/// own recorded steps correctly, which is what comparing the recording with
/// itself would have missed.
///
/// Thirteen pairs the recording holds: six in `find-and-list`, five in
/// `find-window`, one in `pattern-on-empty-store` and one in `clear`. The three
/// whole-list steps whose pattern the runtime refuses are skipped, because
/// neither method answers them, and the bound below fails if fewer pairs than
/// that are found — so a store that refused a pattern the pin answered, or one
/// that answered no keys where the recording lists some, drops below it too.
#[test]
fn find_and_count_agree_on_the_same_pattern() {
    let fixture = fixture();
    let mut pairs = 0usize;
    for case in cases(&fixture) {
        let name = text(case, "name");
        let mut store = LinksetStore::new();
        for (step, recorded) in case["steps"]
            .as_array()
            .unwrap()
            .iter()
            .zip(case["log"].as_array().unwrap())
        {
            let answer = replay(&mut store, step);
            // A whole-list find: `start` at or below zero skips nothing and a
            // `count` below 1 means every match (210–211). The `&&` chain keeps
            // `signed` off the steps that carry no window, which is most of them.
            let whole_list = text(step, "op") == "find"
                && recorded["error"].is_null()
                && signed(step, "start") <= 0
                && signed(step, "count") < 1;
            if !whole_list {
                continue;
            }
            let pattern = text(step, "pattern").to_owned();
            let keys = match answer["keys"].as_array() {
                Some(keys) => keys,
                None => {
                    panic!(
                        "case {name}: the store's find of {pattern:?} answered no keys: {answer}"
                    )
                }
            };
            let counted = match store.count_matches(&pattern) {
                Ok(counted) => counted,
                Err(error) => panic!(
                    "case {name}: the store refused {pattern:?}, which the recording answers: {error}"
                ),
            };
            pairs += 1;
            assert_eq!(
                counted as usize,
                keys.len(),
                "case {name}: pattern {pattern:?} found {} keys and counted {counted}",
                keys.len()
            );
        }
    }
    assert!(
        pairs >= 13,
        "the recording pairs {pairs} find against a count, too few"
    );
}

/// `find-window`'s arrays compare exactly, not as sets.
///
/// [`the_recorded_steps_match_the_pin`] normalises a key list on both sides,
/// because the pin's `SortedList` order is cultural and this store's is ordinal.
/// The five lowercase keys `find-window` records have one order — the recording
/// holds that, asserted below — so a window into them picks the same keys on
/// both sides and the normalisation changes nothing. This test replays that case
/// without normalising, which is what makes `start` and `count` checked by
/// position rather than by membership: an implementation that ignored `start`,
/// that took `count` from the end, or that answered the store's list in reverse
/// fails here and passes the normalised one.
#[test]
fn the_windowed_arrays_compare_exactly_where_the_two_orders_agree() {
    let fixture = fixture();
    let case = cases(&fixture)
        .into_iter()
        .find(|case| text(case, "name") == "find-window")
        .unwrap_or_else(|| panic!("the recording holds no find-window case"));
    let name = text(case, "name");
    let steps = case["steps"].as_array().unwrap();
    let log = case["log"].as_array().unwrap();
    assert_eq!(
        steps.len(),
        log.len(),
        "case {name}: the steps and the log disagree"
    );

    // The premise: the pin's own list of those five keys is already ordinal, so
    // one order serves both sides and a window means the same keys to both.
    for (step, recorded) in steps.iter().zip(log) {
        if text(step, "op") != "sub-list"
            || signed(step, "count") != 0
            || signed(step, "start") != 0
        {
            continue;
        }
        let keys = recorded["keys"]
            .as_array()
            .unwrap_or_else(|| panic!("case {name}: the whole list answers no keys"));
        let sorted: Vec<String> = keys
            .iter()
            .map(|key| key.as_str().unwrap_or_default().to_owned())
            .collect();
        let mut ordinal = sorted.clone();
        ordinal.sort();
        assert_eq!(
            sorted, ordinal,
            "case {name}: the pin's order of these keys is not ordinal, so a window \
             would not compare exactly"
        );
        assert!(
            sorted.len() >= 5,
            "case {name}: the list is too short to window"
        );
    }

    let mut store = LinksetStore::new();
    let mut exact = Vec::new();
    for (step, recorded) in steps.iter().zip(log) {
        let replayed = replay(&mut store, step);
        assert_eq!(
            replayed,
            *recorded,
            "case {name}: step {} does not match the recording exactly",
            text(step, "op")
        );
        if replayed["keys"].is_array() || replayed["count"].is_number() {
            exact.push(replayed);
        }
    }
    let windows = exact
        .iter()
        .filter(|entry| matches!(text(entry, "op"), "sub-list" | "find"))
        .count();
    assert!(
        windows >= 14,
        "the case answers {windows} windows, too few to check start and count"
    );
    // The negative starts answered rather than threw, which is the row's claim
    // about `Skip` measured false at the pin.
    for (step, recorded) in steps.iter().zip(log) {
        if !matches!(text(step, "op"), "sub-list" | "find") || signed(step, "start") >= 0 {
            continue;
        }
        assert!(
            recorded["error"].is_null(),
            "step {} with a negative start threw: {recorded}",
            text(step, "op")
        );
    }
}

/// A negative `start` keeps every key and throws nothing.
///
/// The row says "A negative start throws from `Skip`". It does not: on .NET 10
/// `Enumerable.Skip` returns the whole sequence for a count at or below zero, so
/// `GetLinksetDataSubList` 239 and `FindLinksetDataKeys` 220 answer their whole
/// list. `docs/found/Q601.md` records the measurement. This holds the behaviour
/// from both sides — the store answers, and the recording says the pin did too.
#[test]
fn a_negative_start_keeps_every_key_and_does_not_throw() {
    let store = window_store();
    let whole = store.sub_list(0, 0);
    assert_eq!(whole.len(), 5);
    for start in [-1, -2, i32::MIN] {
        assert_eq!(
            store.sub_list(start, 2),
            whole.iter().take(2).cloned().collect::<Vec<_>>(),
            "sub_list({start}, 2)"
        );
        assert_eq!(
            store
                .find_keys("eta", start, 0)
                .expect("a negative start answers"),
            store
                .find_keys("eta", 0, 0)
                .expect("a negative start answers"),
            "find_keys(\"eta\", {start}, 0)"
        );
    }
    // A start past the end answers nothing, and a count below 1 means every key.
    assert!(store.sub_list(5, 2).is_empty());
    assert!(store.sub_list(i32::MAX, 2).is_empty());
    assert_eq!(store.sub_list(0, -1), whole);
    assert_eq!(store.sub_list(0, 0), whole);
    assert_eq!(store.sub_list(0, 99), whole);

    let fixture = fixture();
    let mut checked = 0usize;
    for case in cases(&fixture) {
        for (step, recorded) in case["steps"]
            .as_array()
            .unwrap()
            .iter()
            .zip(case["log"].as_array().unwrap())
        {
            if !matches!(text(step, "op"), "sub-list" | "find") || signed(step, "start") >= 0 {
                continue;
            }
            checked += 1;
            assert!(
                recorded["error"].is_null(),
                "case {}: a negative start threw at the pin: {recorded}",
                text(case, "name")
            );
        }
    }
    assert!(
        checked >= 4,
        "the recording holds {checked} negative starts, too few"
    );
}

/// The arrays this store answers are in its own key order.
///
/// The pin's are in its `SortedList`'s cultural order, so the recording compares
/// the two as sets. What this holds is the other half: that this side is
/// consistent and ordinal, which is what [`skip_take`] and the [`BTreeMap`]
/// together promise and what a reverse, a hash or an insertion order would
/// break. The keys are `order_store`'s, whose two orders differ, so the
/// assertion is not true of a list that happened to agree.
#[test]
fn the_arrays_this_store_answers_are_in_its_own_key_order() {
    let mut store = order_store();
    let ordinal: Vec<String> = store.keys().map(str::to_owned).collect();
    let mut sorted = ordinal.clone();
    sorted.sort();
    assert_eq!(ordinal, sorted, "this store holds its keys ordinally");
    // The premise that makes the comparison worth anything: the pin listed the
    // same eight keys in a different order, so the replay's set comparison is
    // not comparing two orders that happen to agree.
    let fixture = fixture();
    let case = cases(&fixture)
        .into_iter()
        .find(|case| text(case, "name") == "find-and-list")
        .unwrap_or_else(|| panic!("the recording holds no find-and-list case"));
    let pinned = case["log"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| text(entry, "op") == "order")
        .and_then(|entry| entry["keys"].as_array())
        .unwrap_or_else(|| panic!("find-and-list records no order"));
    let pinned: Vec<String> = pinned
        .iter()
        .map(|key| key.as_str().unwrap_or_default().to_owned())
        .collect();
    let mut pinned_keys = pinned.clone();
    pinned_keys.sort();
    assert_eq!(
        pinned_keys, ordinal,
        "the two cases hold the same eight keys"
    );
    assert_ne!(
        pinned, ordinal,
        "the pin's order is this store's, so nothing diverges"
    );
    assert_eq!(store.sub_list(0, 0), ordinal);
    assert_eq!(store.sub_list(0, -1), ordinal);
    assert_eq!(
        store.find_keys(".", 0, 0).expect("every key matches"),
        ordinal
    );
    assert_eq!(
        store.find_keys("^a", 0, 0).expect("anchored"),
        ["a-b", "a_b"]
    );
    let deleted = store
        .multi_delete(".", "")
        .expect("an unprotected store deletes")
        .keys;
    assert_eq!(deleted, ordinal);
    assert!(store.keys().next().is_none(), "every key was deleted");
}

/// `DeleteLinksetDataKey` 170–195's three answers and its order of tests.
///
/// The blank-key test is before the lock and before the empty-store test, so it
/// answers −1 either way; the empty-store test then answers −1; then an absent
/// key; then a stored password that does not match answers 1; and only then is
/// the key removed and its cost given back. An unprotected key goes by any pass.
#[test]
fn the_delete_answers_the_pins_three_codes_in_its_own_order() {
    let mut empty = LinksetStore::new();
    assert_eq!(empty.delete_key("alpha", ""), delete::NO_KEY);
    assert_eq!(empty.delete_key("", ""), delete::NO_KEY);
    assert_eq!(empty.bytes_used(), 0);

    let mut store = LinksetStore::new();
    assert_eq!(store.add_or_update_key("alpha", "1", ""), code::OK);
    assert_eq!(store.add_or_update_key("beta", "2", "pw"), code::OK);
    assert_eq!(store.add_or_update_key("gamma", "", ""), code::OK);
    let charged = store.bytes_used();
    // A blank key is refused before the store is looked at, and costs nothing.
    for key in ["", " ", "\t\n", " ", " 　"] {
        assert_eq!(
            store.delete_key(key, ""),
            delete::NO_KEY,
            "delete of {key:?}"
        );
    }
    assert_eq!(
        store.bytes_used(),
        charged,
        "a refused delete moved the account"
    );
    assert_eq!(store.delete_key("epsilon", ""), delete::NO_KEY);
    // The password is tested after the lookup, so a wrong pass answers 1 and the
    // key stays.
    assert_eq!(store.delete_key("beta", ""), delete::PROTECTED);
    assert_eq!(store.delete_key("beta", "wrong"), delete::PROTECTED);
    assert_eq!(store.bytes_used(), charged);
    assert_eq!(store.get("beta"), Some(("2", "pw")));
    assert_eq!(
        charged, 48,
        "alpha 6, beta 37 with the password floor, gamma 5"
    );
    assert_eq!(store.delete_key("beta", "pw"), delete::REMOVED);
    // `beta` leaves the account whole: 4 bytes of key, 1 of value and the
    // 32-byte floor on its two-byte password.
    assert_eq!(store.bytes_used(), 11);
    // An unprotected key goes by any supplied pass.
    assert_eq!(store.delete_key("alpha", "anything"), delete::REMOVED);
    assert_eq!(store.bytes_used(), 5);
    // `gamma`'s empty value was never charged, so the 5 that leave are its key.
    assert_eq!(store.delete_key("gamma", ""), delete::REMOVED);
    assert_eq!(store.bytes_used(), 0);
    assert!(store.keys().next().is_none());
    assert_eq!(store.delete_key("gamma", ""), delete::NO_KEY);
}

/// `Clear` 42–50 puts the account back to a whole one, including from a store
/// that carries `BytesUsed` past [`LINKSETDATA_MAX`].
///
/// It assigns the two figures rather than running
/// [`LinksetStore::accounting_delta`], so the clamped `BytesFree` of an
/// over-cap store is replaced by 131072 and not recomputed. The recording's
/// `clear-a-full-store` case is the measurement; this holds the property.
#[test]
fn a_clear_puts_the_account_back_to_a_whole_store() {
    let mut store = LinksetStore::new();
    for index in 0..140 {
        let key = format!("k{index}");
        assert_eq!(
            store.add_or_update_key(&key, &"x".repeat(1_000), ""),
            if index < 131 {
                code::OK
            } else {
                code::NO_MEMORY
            }
        );
    }
    assert!(store.over_limit());
    assert!(store.bytes_used() > LINKSETDATA_MAX, "TB224's overshoot");
    assert_eq!(store.bytes_free(), 0);
    store.clear();
    assert_eq!(store.bytes_used(), 0);
    assert_eq!(store.bytes_free(), LINKSETDATA_MAX);
    assert!(!store.over_limit());
    assert!(store.keys().next().is_none());
    assert_eq!(store.read_key("k0", ""), "");
    // A cleared store takes writes again, from the whole account.
    assert_eq!(store.add_or_update_key("k0", "s", ""), code::OK);
    assert_eq!(store.bytes_used(), 3);
    // And clearing an empty store changes nothing.
    let mut fresh = LinksetStore::new();
    fresh.clear();
    assert_eq!(fresh.bytes_used(), 0);
    assert_eq!(fresh.bytes_free(), LINKSETDATA_MAX);
}

/// `LinksetDataMultiDelete` 270–305: what it deletes, what it refuses, and what
/// it counts.
///
/// A matching key whose stored password does not match the supplied one stays in
/// the store and is counted in `not_deleted`; a matching key with an empty stored
/// password is deleted by any pass; a key the pattern never matched is counted by
/// neither. The account gives each deleted key's cost back.
#[test]
fn a_multi_delete_counts_what_it_deleted_and_what_it_refused() {
    let mut store = LinksetStore::new();
    for (key, value, pass) in [
        ("key1", "v", ""),
        ("key2", "v", "pw"),
        ("key3", "v", ""),
        ("other", "v", ""),
    ] {
        assert_eq!(store.add_or_update_key(key, value, pass), code::OK);
    }
    let out = store
        .multi_delete("^key", "")
        .expect("a pattern the runtime accepts");
    assert_eq!(out.keys, ["key1", "key3"], "the deleted keys, in key order");
    assert_eq!(out.deleted, 2);
    assert_eq!(out.not_deleted, 1, "key2's stored password did not match");
    assert_eq!(store.keys().collect::<Vec<_>>(), ["key2", "other"]);
    // 53 were charged — key1 5, key2 37 with the password floor, key3 5, other
    // 6 — and the two deleted keys give 10 back. What stays is key2's 37 and
    // other's 6.
    assert_eq!(store.bytes_used(), 43);

    // The same pattern from a store that holds a key throws, and deletes nothing.
    let mut full = LinksetStore::new();
    assert_eq!(full.add_or_update_key("key1", "v", ""), code::OK);
    let charged = full.bytes_used();
    let error = full
        .multi_delete("(bad", "")
        .expect_err("a pattern the runtime refuses");
    assert!(
        matches!(error, MatchError::Invalid { .. }),
        "{error:?} is not the pin's parse error"
    );
    assert_eq!(
        full.keys().collect::<Vec<_>>(),
        ["key1"],
        "a throw deleted nothing"
    );
    assert_eq!(full.bytes_used(), charged, "a throw moved the account");

    // An empty store answers before it builds a Regex at 280, so the same
    // pattern answers from it. The recording's `pattern-on-empty-store` case is
    // the measurement of that, and of the three other early returns beside it.
    let mut empty = LinksetStore::new();
    assert_eq!(
        empty
            .multi_delete("(bad", "")
            .expect("an empty store answers before the Regex is built"),
        MultiDelete::default()
    );

    // A pattern that matches nothing deletes nothing and counts nothing.
    assert_eq!(
        store
            .multi_delete("zz", "")
            .expect("a pattern that matches nothing"),
        MultiDelete::default()
    );
}

/// A pattern the pin refuses throws from all three methods that build one, and
/// from `find_keys` only — the other two answer first when the store is empty.
///
/// `FindLinksetDataKeys` 205–221 builds its key list at 207 and its `Regex` at
/// 208 whatever that list holds, so a refused pattern throws from an empty store
/// too. `LinksetDataCountMatches` 250–268 answers 0 at 254–255 before it builds
/// one at 257, and `LinksetDataMultiDelete` 270–305 returns at 277–278 before
/// 280. The recording holds all four verdicts; this holds the rule.
#[test]
fn a_refused_pattern_throws_where_the_pin_builds_its_regex() {
    let mut empty = LinksetStore::new();
    let error = empty
        .find_keys("(bad", 0, 0)
        .expect_err("find_keys builds its Regex at 208 whatever the key list holds");
    assert!(
        matches!(&error, MatchError::Invalid { message } if message == "Invalid pattern '(bad' at offset 4. Not enough )'s."),
        "{error:?}"
    );
    assert_eq!(
        empty.count_matches("(bad").expect("254 answers before 257"),
        0
    );
    assert_eq!(
        empty
            .multi_delete("(bad", "")
            .expect("277 answers before 280"),
        MultiDelete::default()
    );
    assert!(empty.sub_list(0, 0).is_empty());

    let mut store = window_store();
    assert!(store.find_keys("[", 0, 0).is_err());
    assert!(store.count_matches("[[").is_err());
    assert!(store.multi_delete("[[", "").is_err());
    assert_eq!(
        store.keys().collect::<Vec<_>>().len(),
        5,
        "a throw deleted nothing"
    );
}

/// The bound section 5 item 15 adds: a pattern the pin matches unbounded stops
/// at [`super::PATTERN_BOUND`] and reports its own limit id.
///
/// The pin builds `new Regex(pattern, RegexOptions.CultureInvariant)` at 208,
/// 257 and 280 with no match timeout and no `REGEX_DEFAULT_MATCH_TIMEOUT` in
/// `Source/`, so `(a+)+b` against a run of `a`s never answers there. It cannot
/// be recorded, which is why the fixture keeps the pin's unbounded match and
/// this test carries the bound. The deadline is one per call, not one per key, so
/// a store of many keys does not multiply it.
///
/// This is the only test in the crate that moves `linkset.pattern-match-timeout`,
/// and libtest runs test bodies in parallel, so the counter is read as a delta
/// around this one call rather than compared to a fixed number.
#[test]
fn a_pattern_past_the_bound_stops_the_call_and_reports_the_id() {
    fn hits(id: &str) -> u64 {
        ferroan_diag::metrics()
            .lines()
            .find(|line| {
                line.contains(&format!("limit=\"{id}\"")) && line.contains("action=\"refuse\"")
            })
            .and_then(|line| line.rsplit_once(' '))
            .and_then(|(_, count)| count.parse().ok())
            .unwrap_or(0)
    }

    let mut store = LinksetStore::new();
    // 40 `a`s and no `b`: `(a+)+b` backtracks over every split of the run.
    let key = "a".repeat(40);
    assert_eq!(store.add_or_update_key(&key, "v", ""), code::OK);
    let before = hits(ferroan_diag::LINKSET_PATTERN_MATCH_TIMEOUT);
    let started = std::time::Instant::now();
    let error = store
        .find_keys("(a+)+b", 0, 0)
        .expect_err("the bound must stop this, as the pin cannot");
    let elapsed = started.elapsed();
    assert!(
        matches!(&error, MatchError::Timeout { message } if message.starts_with("The Regex engine has timed out")),
        "{error:?} is not a timeout"
    );
    assert!(
        elapsed.as_millis() >= 200,
        "the call returned in {elapsed:?}, which is inside the 250 ms bound"
    );
    assert!(
        hits(ferroan_diag::LINKSET_PATTERN_MATCH_TIMEOUT) > before,
        "the timeout did not report linkset.pattern-match-timeout"
    );
    // The same call answers the same refusal from the count and the delete, and
    // the store is untouched by all three.
    assert!(store.count_matches("(a+)+b").is_err());
    assert!(store.multi_delete("(a+)+b", "").is_err());
    assert_eq!(store.keys().collect::<Vec<_>>(), [key.as_str()]);
}

/// A bound that stops a `multi_delete` part way leaves the deletions it already
/// made in place, which the pin cannot do and no recording can show:
/// `LinksetData.cs` 280 builds its `Regex` with no match timeout, so the pin
/// deletes every key it matches and then answers.
///
/// `super::PATTERN_BOUND` is Ferroan's own, and `docs/found/Q601.md` and the
/// `docs/LIMITS.md` row record what follows. The first alternative of
/// `^aaa$|(a+)+b` matches `aaa` at once and deletes it; the second backtracks
/// over a run of forty `a`s and stops the call; and the caller is handed the
/// timeout instead of the `MultiDelete` that would have named what went and what
/// stayed. The store keeps the first deletion and gives its cost back, so the
/// account moves with a call that answered nothing.
///
/// Both alternatives are anchored because `Regex.IsMatch` is a search and not a
/// full match: an unanchored `aaa` matches inside the run of forty `a`s too, so
/// `(aaa)|(a+)+b` deletes both keys in microseconds and never reaches the
/// backtracking this test is about. That first shape was tried and answered
/// `deleted: 2`, which is the measurement the anchoring comes from.
///
/// This is also the many-key case the bound's own comment names. One
/// `MatchClock` serves the whole call, so the second key is matched against the
/// deadline the first one started rather than against a fresh one: a store of
/// many keys does not multiply the bound.
///
/// Nothing in this file can show that, and the test is in `ferroan-regex`'s
/// `deadline_tests`, `a_shared_clock_leaves_the_next_subject_no_time`. All
/// three callers here write `clock.is_match(...)?`, so the first subject to
/// pass the deadline abandons the call and a second one is never matched;
/// the sharing is observable only by asking one clock about two subjects,
/// which is what that test does, and its difference is in the answer rather
/// than in a duration, so it does not depend on how loaded the host is.
#[test]
fn a_bound_that_stops_a_multi_delete_part_way_leaves_the_earlier_deletion() {
    let mut store = LinksetStore::new();
    let slow = "a".repeat(40);
    // Ordinal order puts `aaa` before a longer run of the same letter, so the
    // call reaches the key it matches and deletes it before the key that
    // backtracks. A store that walked its keys in another order, or a bound that
    // fired on the first key, would leave both here or delete neither.
    assert_eq!(store.add_or_update_key("aaa", "v", ""), code::OK);
    assert_eq!(store.add_or_update_key(&slow, "v", ""), code::OK);
    // 4 and 41 bytes: the key and the value, and an empty stored password
    // charges nothing, which is the recording's `cost` case rule.
    assert_eq!(store.bytes_used(), 45);

    let started = std::time::Instant::now();
    let error = store
        .multi_delete("^aaa$|(a+)+b", "")
        .expect_err("the bound must stop the second key, as the pin cannot");
    let elapsed = started.elapsed();
    assert!(
        matches!(&error, MatchError::Timeout { message } if message.starts_with("The Regex engine has timed out")),
        "{error:?} is not a timeout"
    );
    assert!(
        elapsed.as_millis() >= 200,
        "the call returned in {elapsed:?}, which is inside the 250 ms bound"
    );
    assert_eq!(
        store.keys().collect::<Vec<_>>(),
        [slow.as_str()],
        "the key the pattern matched must be gone and the one that stopped the call must stay"
    );
    assert_eq!(
        store.bytes_used(),
        41,
        "the deleted key's 4 bytes must come out of the account"
    );
}

/// The abandonment is any `MatchError` inside the key loop, not only a
/// timeout: a key past `regex.subject-chars` is refused by
/// `MatchClock::is_match`'s `encode_subject` exactly as a past-deadline search
/// is, and the entries deleted before it stay deleted.
///
/// The pin cannot reach this: `LinksetData.cs` 280 builds its `Regex` with no
/// subject cap and .NET matches a 65,537-unit key where Ferroan refuses it, so
/// the pin deletes every matching key. `docs/found/Q601.md` and the
/// `regex.subject-chars` and `linkset.pattern-match-timeout` rows record it.
///
/// The store admits the long key: `add_or_update_key` refuses only once
/// `BytesFree` is at or below 0, and one 65,538-byte entry fits the
/// 131,072-byte account, so the refusal is the subject cap and not the store's
/// own limit. Ordinal order puts `aaa` before a run of `z`s, so the call
/// deletes the first key before it reaches the one the cap refuses; a store
/// that walked its keys in another order, or a loop that treated the refusal
/// as a non-match, would leave both keys here or answer `Ok`.
#[test]
fn a_key_past_the_subject_cap_abandons_the_multi_delete_after_the_earlier_deletion() {
    let mut store = LinksetStore::new();
    // One UTF-16 unit past `regex.subject-chars` (65,536), all ASCII so the
    // key's UTF-8 length is the same figure.
    let long = "z".repeat(ferroan_regex::SUBJECT_CHAR_LIMIT as usize + 1);
    assert_eq!(store.add_or_update_key("aaa", "v", ""), code::OK);
    assert_eq!(store.add_or_update_key(&long, "v", ""), code::OK);
    // 4 and 65,538 bytes: the two keys and their values, and empty stored
    // passwords charge nothing, which is the recording's `cost` case rule.
    assert_eq!(store.bytes_used(), 65_542);

    let error = store
        .multi_delete(".", "")
        .expect_err("the subject cap must refuse the long key");
    assert!(
        matches!(&error, MatchError::Limit { id } if *id == ferroan_diag::REGEX_SUBJECT_CHARS),
        "{error:?} is not the subject-cap refusal"
    );
    assert_eq!(
        store.keys().collect::<Vec<_>>(),
        [long.as_str()],
        "the key deleted before the refusal must be gone and the refused one stay"
    );
    assert_eq!(
        store.bytes_used(),
        65_538,
        "the deleted key's 4 bytes must come out of the account"
    );
}

// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The fixture replay: every case of `fixtures/iar/load.json` runs through
//! the port and compares against what the pin recorded.
//!
//! Each case carries two parts. Part A runs the whole `load iar` command
//! through `load_iar_command` and compares the log lines, the option
//! exception, the loaded event, and the tree the command left behind; unrecorded
//! pre-runs listed by the case run first, and only the tree they leave behind
//! carries into the recorded run. Part B runs the request alone through
//! `load_iar` against the recording stub and compares the service calls, the
//! notices, and the loaded nodes; the pin recorded no asset stores, which is
//! Q682's boundary.
//!
//! The fixture rows already carry the oracle's tokens: a seeded id stays
//! literal and a minted id reads `<uuid:N>` in first-appearance order, so the
//! run folds its own ids the same way and compares. A link item's asset id is
//! the remapped target id the load minted, so it folds too. A `"<now>"`
//! creation date compares against the test's clock, since the pin recorded
//! its own. A case marked `prefix` compares with the Rust notices as a prefix
//! of the pin's, both sides minus the failed-summary line: a pull-parser
//! position (a truncated or malformed document's line and column) is not
//! reproducible from the tree parse, and the event's exception message follows
//! it; the tree and the succeeded flag still compare exactly.

use std::collections::HashSet;

use base64::Engine;
use serde_json::{Value, json};
use uuid::Uuid;

use super::testrig::{
    CallRecord, DumpRow, MemoryInventory, RecordingInventory, TestAccounts, Tokenizer,
};
use super::{
    ASSET_TYPE_LINK, IarFolder, IarInventory, IarItem, IarOutcome, IarUser, NodeKind, Notice,
    load_iar, load_iar_command,
};

/// The revision the fixture recorded.
const REVISION: &str = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";
/// How far a `"<now>"` creation date may sit from the test's clock.
const NOW_TOLERANCE_SECS: i64 = 600;

#[test]
fn the_iar_load_matches_the_pin10_fixture() {
    let document = fixture();
    assert_eq!(
        document["revision"].as_str(),
        Some(REVISION),
        "the fixture was recorded at another revision"
    );
    let cases = document["cases"]
        .as_array()
        .unwrap_or_else(|| panic!("the fixture lists no cases"));
    assert!(!cases.is_empty(), "the fixture lists no cases");
    let mut seen = HashSet::new();
    for case in cases {
        let name = case["name"]
            .as_str()
            .unwrap_or_else(|| panic!("a case has no name"));
        assert!(seen.insert(name), "duplicate case {name}");
        run_case(case, name);
    }
}

fn fixture() -> Value {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/iar/load.json");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
    serde_json::from_str(&text)
        .unwrap_or_else(|error| panic!("{} is not valid JSON: {error}", path.display()))
}

fn run_case(case: &Value, name: &str) {
    let archive = decode_archive(case, name);
    let seed = build_seed(case, name);
    if let Some(part_a) = case.get("part_a").filter(|value| !value.is_null()) {
        run_part_a(case, part_a, &seed, &archive, name);
    }
    if let Some(part_b) = case.get("part_b").filter(|value| !value.is_null()) {
        run_part_b(case, part_b, &seed, &archive, name);
    }
}

/// The seed section: the accounts, the folders, and the ids that stay
/// literal through the tokenizer.
struct Seed {
    users: Vec<IarUser>,
    passwords: Vec<(Uuid, String)>,
    folders: Vec<IarFolder>,
    seed_ids: Vec<Uuid>,
}

fn build_seed(case: &Value, name: &str) -> Seed {
    let mut seed = Seed {
        users: Vec::new(),
        passwords: Vec::new(),
        folders: Vec::new(),
        seed_ids: Vec::new(),
    };
    let accounts = case["seed"]["accounts"]
        .as_array()
        .unwrap_or_else(|| panic!("{name}: the seed lists no accounts"));
    for account in accounts {
        let context = format!("{name}: seed account");
        let id = uuid_field(&account["id"], &context);
        let first = text_field(&account["first"], &context).to_owned();
        let last = text_field(&account["last"], &context).to_owned();
        let password = text_field(&account["password"], &context).to_owned();
        seed.users.push(IarUser {
            id,
            first: first.clone(),
            last: last.clone(),
        });
        seed.passwords.push((id, password));
        seed.seed_ids.push(id);
    }
    let folders = case["seed"]["folders"]
        .as_array()
        .unwrap_or_else(|| panic!("{name}: the seed lists no folders"));
    for folder in folders {
        let context = format!("{name}: seed folder");
        let id = uuid_field(&folder["id"], &context);
        let owner = uuid_field(&folder["owner"], &context);
        let folder_name = text_field(&folder["name"], &context).to_owned();
        let folder_type = i16::try_from(number_field(&folder["type"], &context))
            .unwrap_or_else(|error| panic!("{context}: type {error}"));
        let parent = uuid_field(&folder["parent"], &context);
        let version = u16::try_from(number_field(&folder["version"], &context))
            .unwrap_or_else(|error| panic!("{context}: version {error}"));
        seed.folders.push(IarFolder {
            id,
            name: folder_name,
            owner,
            folder_type,
            parent,
            version,
        });
        seed.seed_ids.push(id);
    }
    seed
}

fn run_part_a(case: &Value, part_a: &Value, seed: &Seed, archive: &[u8], name: &str) {
    let context = format!("{name}: part A");
    let compare = compare_mode(case, name);
    let command: Vec<String> = case["command"]
        .as_array()
        .unwrap_or_else(|| panic!("{context}: the case lists no command"))
        .iter()
        .map(|argument| text_field(argument, &context).to_owned())
        .collect();
    let argv: Vec<&str> = command.iter().map(String::as_str).collect();
    let mut inventory = MemoryInventory::new();
    for folder in &seed.folders {
        inventory.seed_folder(folder.clone());
    }
    let mut accounts = TestAccounts::new(seed.users.clone(), seed.passwords.clone());
    // The unrecorded runs the case lists, in order: the merge-after case
    // loads plainly first so the recorded merge resolves names against the
    // folders that run left. Their logs and events drop with the run; only
    // the tree they leave behind carries into the recorded one.
    let pre_runs = case["pre_runs"]
        .as_array()
        .unwrap_or_else(|| panic!("{context}: pre_runs is missing"));
    for pre in pre_runs {
        let pre_argv: Vec<&str> = pre
            .as_array()
            .unwrap_or_else(|| panic!("{context}: a pre-run is not an argv array"))
            .iter()
            .map(|argument| text_field(argument, &context))
            .collect();
        load_iar_command(&pre_argv, archive, &mut inventory, &mut accounts);
    }
    let report = load_iar_command(&argv, archive, &mut inventory, &mut accounts);
    compare_logs(&part_a["logs"], &report.notices, compare, &context);
    let option_exception = part_a
        .get("option_exception")
        .unwrap_or_else(|| panic!("{context}: option_exception is missing"));
    match option_exception {
        Value::Null => assert!(
            report.option_exception.is_none(),
            "{context}: the run raised an option exception the fixture does not record"
        ),
        Value::String(message) => assert_eq!(
            Some(message.as_str()),
            report.option_exception.as_deref(),
            "{context}: the option exception differs"
        ),
        other => panic!("{context}: option_exception is neither null nor a string: {other}"),
    }
    compare_event(&part_a["event"], &report.outcome, compare, &context);
    // The tree the command left behind: the canonical dump from the case
    // user's root, which the command's own user may not be.
    let user = resolve_user(seed, &case["user"], &context);
    let root = inventory
        .get_root_folder(user.id)
        .unwrap_or_else(|| panic!("{context}: the seed has no root folder for {}", user.id));
    let mut tokenizer = Tokenizer::new(&seed.seed_ids);
    let rows: Vec<Value> = inventory
        .dump(&root)
        .iter()
        .map(|row| dump_row_json(row, &mut tokenizer))
        .collect();
    compare_rows(&part_a["tree"], &rows, &format!("{context}: tree"));
}

fn run_part_b(case: &Value, part_b: &Value, seed: &Seed, archive: &[u8], name: &str) {
    let context = format!("{name}: part B");
    let compare = compare_mode(case, name);
    let user = resolve_user(seed, &case["user"], &context);
    let refuse_items: Vec<String> = part_b["refuse_items"]
        .as_array()
        .unwrap_or_else(|| panic!("{context}: refuse_items is missing"))
        .iter()
        .map(|item| text_field(item, &context).to_owned())
        .collect();
    let mut recording = RecordingInventory::new(&seed.folders, refuse_items);
    let mut accounts = TestAccounts::new(seed.users.clone(), seed.passwords.clone());
    let merge = case["merge"]
        .as_bool()
        .unwrap_or_else(|| panic!("{context}: merge is missing"));
    let inv_path = text_field(&case["inv_path"], &context);
    let report = load_iar(
        archive,
        merge,
        &user,
        inv_path,
        &mut recording,
        &mut accounts,
    );
    let mut tokenizer = Tokenizer::new(&seed.seed_ids);
    let calls: Vec<Value> = recording
        .calls
        .iter()
        .map(|call| match call {
            CallRecord::Folder(folder) => folder_json(folder, &mut tokenizer),
            CallRecord::Item(item) => item_json(item, &mut tokenizer),
        })
        .collect();
    compare_rows(&part_b["calls"], &calls, &format!("{context}: calls"));
    compare_logs(&part_b["logs"], &report.notices, compare, &context);
    let loaded: Vec<Value> = report
        .loaded_nodes
        .iter()
        .map(|node| {
            json!({
                "id": tokenizer.fold(node.id),
                "kind": match node.kind {
                    NodeKind::Folder => "folder",
                    NodeKind::Item => "item",
                },
                "name": node.name,
            })
        })
        .collect();
    compare_rows(&part_b["loaded"], &loaded, &format!("{context}: loaded"));
    let stores = part_b["stores"]
        .as_array()
        .unwrap_or_else(|| panic!("{context}: stores is missing"));
    assert!(
        stores.is_empty(),
        "{context}: the pin recorded {} stores; Q682 stores no asset bodies",
        stores.len()
    );
}

fn resolve_user(seed: &Seed, user: &Value, context: &str) -> IarUser {
    let first = text_field(&user["first"], context);
    let last = text_field(&user["last"], context);
    seed.users
        .iter()
        .find(|candidate| candidate.first == first && candidate.last == last)
        .cloned()
        .unwrap_or_else(|| panic!("{context}: the seed has no account for {first} {last}"))
}

fn compare_mode(case: &Value, name: &str) -> &'static str {
    match case
        .get("compare")
        .and_then(Value::as_str)
        .unwrap_or("full")
    {
        "full" => "full",
        "prefix" => "prefix",
        other => panic!("{name}: unknown compare mode {other}"),
    }
}

/// The failed-summary line's fixed prefix. A `prefix` case drops it from both
/// sides: the line carries the caught exception's message, and a pull-parser
/// position (a malformed or truncated document's line and column) is not
/// reproducible from the tree parse. The event compare still pins the
/// succeeded flag and the exception's presence.
const FAILED_PREFIX: &str = "[INVENTORY ARCHIVER]: Archive load for";

fn compare_logs(expected: &Value, got: &[Notice], compare: &str, context: &str) {
    let expected_rows: Vec<Value> = expected
        .as_array()
        .unwrap_or_else(|| panic!("{context}: logs must be an array"))
        .to_vec();
    let got_rows: Vec<Value> = got
        .iter()
        .map(|notice| json!({"level": notice.level.as_str(), "message": notice.message}))
        .collect();
    let (expected_rows, got_rows) = if compare == "prefix" {
        (without_failed(expected_rows), without_failed(got_rows))
    } else {
        (expected_rows, got_rows)
    };
    if compare == "prefix" {
        assert!(
            got_rows.len() <= expected_rows.len(),
            "{context}: the run logged {} lines, past the fixture's {}",
            got_rows.len(),
            expected_rows.len()
        );
    } else {
        assert_eq!(
            expected_rows.len(),
            got_rows.len(),
            "{context}: log line count differs"
        );
    }
    for (index, (expected_row, got_row)) in expected_rows.iter().zip(&got_rows).enumerate() {
        assert_row_eq(expected_row, got_row, &format!("{context}: log {index}"));
    }
}

fn without_failed(rows: Vec<Value>) -> Vec<Value> {
    rows.into_iter()
        .filter(|row| {
            !row["message"]
                .as_str()
                .unwrap_or("")
                .starts_with(FAILED_PREFIX)
        })
        .collect()
}

fn compare_event(expected: &Value, got: &Option<IarOutcome>, compare: &str, context: &str) {
    match expected {
        Value::Null => assert!(
            got.is_none(),
            "{context}: the load fired an event the fixture does not record"
        ),
        Value::Object(_) => {
            let outcome = got.as_ref().unwrap_or_else(|| {
                panic!("{context}: the fixture records an event and the run fired none")
            });
            assert_eq!(
                expected["succeeded"].as_bool(),
                Some(outcome.succeeded),
                "{context}: event succeeded"
            );
            assert_eq!(
                expected["load_count"].as_i64(),
                Some(i64::from(outcome.load_count)),
                "{context}: event load count"
            );
            match expected["exception"].as_str() {
                Some(message) if compare == "full" => assert_eq!(
                    Some(message),
                    outcome.exception.as_deref(),
                    "{context}: event exception"
                ),
                Some(_) => assert!(
                    outcome.exception.is_some(),
                    "{context}: the run threw no exception the fixture records"
                ),
                None => assert!(
                    outcome.exception.is_none(),
                    "{context}: the run threw an exception the fixture does not record"
                ),
            }
        }
        other => panic!("{context}: event is neither null nor an object: {other}"),
    }
}

fn compare_rows(expected: &Value, got: &[Value], context: &str) {
    let expected_rows = expected
        .as_array()
        .unwrap_or_else(|| panic!("{context}: expected an array"));
    assert_eq!(
        expected_rows.len(),
        got.len(),
        "{context}: row count differs"
    );
    for (index, (expected_row, got_row)) in expected_rows.iter().zip(got).enumerate() {
        assert_row_eq(expected_row, got_row, &format!("{context} row {index}"));
    }
}

/// One row, field by field: a `"<now>"` expected value compares against the
/// test's clock, and every other field compares literally.
fn assert_row_eq(expected: &Value, got: &Value, context: &str) {
    let expected_fields = expected
        .as_object()
        .unwrap_or_else(|| panic!("{context}: expected an object"));
    let got_fields = got
        .as_object()
        .unwrap_or_else(|| panic!("{context}: got an object"));
    assert_eq!(
        expected_fields.len(),
        got_fields.len(),
        "{context}: field count differs"
    );
    for (key, expected_value) in expected_fields {
        let got_value = got_fields
            .get(key)
            .unwrap_or_else(|| panic!("{context}: field {key} is missing"));
        if expected_value.as_str() == Some("<now>") {
            let date = got_value
                .as_i64()
                .unwrap_or_else(|| panic!("{context}: {key} is not a number"));
            let now = i64::from(super::unix_now());
            assert!(
                (date - now).abs() <= NOW_TOLERANCE_SECS,
                "{context}: {key} {date} is not within {NOW_TOLERANCE_SECS}s of now {now}"
            );
        } else {
            assert_eq!(expected_value, got_value, "{context}: field {key}");
        }
    }
}

fn dump_row_json(row: &DumpRow, tokenizer: &mut Tokenizer) -> Value {
    match row {
        DumpRow::Folder {
            id,
            name,
            folder_type,
            parent,
            version,
        } => json!({
            "kind": "folder",
            "id": tokenizer.fold(*id),
            "name": name,
            "type": folder_type,
            "parent": tokenizer.fold(*parent),
            "version": version,
        }),
        DumpRow::Item {
            id,
            folder,
            name,
            description,
            inv_type,
            asset_id,
            asset_type,
            sale_type,
            sale_price,
            base_permissions,
            current_permissions,
            everyone_permissions,
            next_permissions,
            group_permissions,
            group_id,
            group_owned,
            flags,
            creation_date,
            experience_id,
            creator_id,
            creator_data,
        } => json!({
            "kind": "item",
            "id": tokenizer.fold(*id),
            "folder": tokenizer.fold(*folder),
            "name": name,
            "description": description,
            "inv_type": inv_type,
            "asset_id": fold_asset_id(tokenizer, *asset_type, *asset_id),
            "asset_type": asset_type,
            "sale_type": sale_type,
            "sale_price": sale_price,
            "base_permissions": base_permissions,
            "current_permissions": current_permissions,
            "everyone_permissions": everyone_permissions,
            "next_permissions": next_permissions,
            "group_permissions": group_permissions,
            "group_id": group_id.to_string(),
            "group_owned": group_owned,
            "flags": flags,
            "creation_date": creation_date,
            "experience_id": experience_id.to_string(),
            "creator_id": creator_id,
            "creator_data": creator_data,
        }),
    }
}

/// The asset id folds only for a link item, whose asset id the load remaps
/// to the minted target id (`LoadInventoryLinks`). An ordinary item's asset
/// id is the archive's own literal — `LoadItem` mints the item's id but
/// never touches its asset id — so it compares as written and a wrong write
/// cannot hide behind a token's first-appearance order.
fn fold_asset_id(tokenizer: &mut Tokenizer, asset_type: i32, asset_id: Uuid) -> Value {
    if asset_type == ASSET_TYPE_LINK {
        json!(tokenizer.fold(asset_id))
    } else {
        json!(asset_id.to_string())
    }
}

fn folder_json(folder: &IarFolder, tokenizer: &mut Tokenizer) -> Value {
    json!({
        "kind": "folder",
        "id": tokenizer.fold(folder.id),
        "name": folder.name,
        "type": folder.folder_type,
        "parent": tokenizer.fold(folder.parent),
        "version": folder.version,
    })
}

fn item_json(item: &IarItem, tokenizer: &mut Tokenizer) -> Value {
    json!({
        "kind": "item",
        "id": tokenizer.fold(item.id),
        "folder": tokenizer.fold(item.folder),
        "name": item.name,
        "description": item.description,
        "inv_type": item.inv_type,
        "asset_id": fold_asset_id(tokenizer, item.asset_type, item.asset_id),
        "asset_type": item.asset_type,
        "sale_type": item.sale_type,
        "sale_price": item.sale_price,
        "base_permissions": item.base_permissions,
        "current_permissions": item.current_permissions,
        "everyone_permissions": item.everyone_permissions,
        "next_permissions": item.next_permissions,
        "group_permissions": item.group_permissions,
        "group_id": item.group_id.to_string(),
        "group_owned": item.group_owned,
        "flags": item.flags,
        "creation_date": item.creation_date,
        "experience_id": item.experience_id.to_string(),
        "creator_id": item.creator_id,
        "creator_data": item.creator_data,
    })
}

fn decode_archive(case: &Value, name: &str) -> Vec<u8> {
    let text = text_field(&case["archive"], name);
    base64::engine::general_purpose::STANDARD
        .decode(text)
        .unwrap_or_else(|error| panic!("{name}: the archive is not base64: {error}"))
}

fn text_field<'a>(value: &'a Value, context: &str) -> &'a str {
    value
        .as_str()
        .unwrap_or_else(|| panic!("{context}: expected a string"))
}

fn uuid_field(value: &Value, context: &str) -> Uuid {
    let text = text_field(value, context);
    Uuid::parse_str(text).unwrap_or_else(|error| panic!("{context}: {text} is not a uuid: {error}"))
}

fn number_field(value: &Value, context: &str) -> i64 {
    value
        .as_i64()
        .unwrap_or_else(|| panic!("{context}: expected a number"))
}

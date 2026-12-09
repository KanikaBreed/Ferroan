// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Q28f: the library tree `ferroan-services::library` reads from the
//! shipped `AppData/inventory/Libraries.xml`, compared with the pin's
//! `LibraryService.GetAllFolders` (LibraryService.cs:273) and
//! `GetMultipleItems` (:304) as `tools/library-oracle` records them.
//!
//! `library_tree_replays_the_recorded_pin` replays the committed
//! `fixtures/library/tree.json` — the digest of the whole tree, the counts
//! and the representative literal cases — against the loader, when the
//! pinned checkout is present. `library_tree_matches_the_oracle` runs the
//! pin's live answers (`cargo xtask library compare` sets the gate) and
//! compares folder by folder, item by item and field by field, in the
//! pin's order.
//!
//! The canonical form the digest covers is specified in
//! `tools/library-oracle/README.md` and implemented identically here and in
//! the oracle. `CreationDate` is left out: both sides initialise it to the
//! wall clock at construction (InventoryItemBase.cs:391), so the two runs
//! cannot agree on its value; both sides assert it is near their own clock.

use std::path::{Path, PathBuf};
use std::process::Command;

use ferroan_services::library::{Library, LibraryItem};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

const FORM: &str = "library-tree-v1";

fn fixture_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/library/tree.json")
}

/// The tree in the pin's `GetAllFolders` order: the root first, then every
/// direct child of a node, then each child's subtree — `TraverseFolder`
/// (LibraryService.cs:288) and the dictionary it fills, not the file order.
fn traversal(library: &Library) -> Vec<Uuid> {
    fn collect(library: &Library, id: Uuid, out: &mut Vec<Uuid>) {
        let Some(folder) = library.folder(id) else {
            return;
        };
        let children = folder.children.clone();
        for child in &children {
            out.push(*child);
        }
        for child in &children {
            collect(library, *child, out);
        }
    }
    let mut out = vec![library.root_id()];
    collect(library, library.root_id(), &mut out);
    out
}

fn folder_record(library: &Library, id: Uuid) -> Value {
    let folder = library.folder(id).expect("folder in traversal");
    json!({
        "id": id.to_string(),
        "parent": folder.parent_id.to_string(),
        "name": folder.name,
        "type": folder.type_code,
        "version": folder.version,
        "owner": folder.owner.to_string(),
        "children": folder.children.iter().map(|child| child.to_string()).collect::<Vec<_>>(),
        "items": folder.items.iter().map(|item| item.to_string()).collect::<Vec<_>>(),
    })
}

fn item_record(item: &LibraryItem) -> Value {
    json!({
        "id": item.id.to_string(),
        "asset_id": item.asset_id.to_string(),
        "folder": item.folder.to_string(),
        "name": item.name,
        "description": item.description,
        "asset_type": item.asset_type,
        "inv_type": item.inv_type,
        "current_permissions": item.current_permissions,
        "next_permissions": item.next_permissions,
        "everyone_permissions": item.everyone_permissions,
        "base_permissions": item.base_permissions,
        "group_permissions": item.group_permissions,
        "flags": item.flags,
        "group_id": item.group_id.to_string(),
        "group_owned": item.group_owned,
        "sale_price": item.sale_price,
        "sale_type": item.sale_type,
        "creator_id": item.creator_id,
        "owner": item.owner.to_string(),
    })
}

/// The items in the collection order the oracle uses: folder traversal
/// order, then each folder's items in order.
fn items_in_order(library: &Library) -> Vec<&LibraryItem> {
    let mut items = Vec::new();
    for id in traversal(library) {
        items.extend(library.child_items(id));
    }
    items
}

fn escape(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('|', "\\p")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\t', "\\t")
}

fn canonical(library: &Library) -> String {
    let mut lines = Vec::new();
    for id in traversal(library) {
        let folder = library.folder(id).expect("folder in traversal");
        lines.push(format!(
            "folder|{}|{}|{}|{}|{}|{}|{}|{}",
            id,
            folder.parent_id,
            escape(&folder.name),
            folder.type_code,
            folder.version,
            folder.owner,
            folder
                .children
                .iter()
                .map(Uuid::to_string)
                .collect::<Vec<_>>()
                .join(","),
            folder
                .items
                .iter()
                .map(Uuid::to_string)
                .collect::<Vec<_>>()
                .join(","),
        ));
    }
    for item in items_in_order(library) {
        lines.push(format!(
            "item|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
            item.id,
            item.asset_id,
            item.folder,
            escape(&item.name),
            escape(&item.description),
            item.asset_type,
            item.inv_type,
            item.current_permissions,
            item.next_permissions,
            item.everyone_permissions,
            item.base_permissions,
            item.group_permissions,
            item.flags,
            item.group_id,
            if item.group_owned { "true" } else { "false" },
            item.sale_price,
            item.sale_type,
            item.creator_id,
            item.owner,
        ));
    }
    lines.join("\n")
}

fn digest(library: &Library) -> String {
    let hash = Sha256::digest(canonical(library).as_bytes());
    hash.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The loader's answer to one `GetMultipleItems` probe: the found items in
/// request order, or `None` where the pin answers `null`.
fn probe_returned(library: &Library, ids: &[Uuid]) -> Value {
    match library.items_by_id(ids) {
        None => Value::Null,
        Some(items) => json!(
            items
                .iter()
                .map(|item| item.id.to_string())
                .collect::<Vec<_>>()
        ),
    }
}

fn parse_ids(value: &Value) -> Vec<Uuid> {
    value
        .as_array()
        .expect("ids array")
        .iter()
        .map(|id| Uuid::parse_str(id.as_str().expect("id string")).expect("uuid"))
        .collect()
}

/// The `item_defaults` probe: the fields Ferroan's item models, plus the
/// near-now check both sides make for `CreationDate`. `experience_id` and
/// `creator_data` are constructor defaults `ReadItemFromConfig` never
/// writes and the loader's item does not model; the recorded C# values are
/// asserted to be those defaults instead.
fn check_item_defaults(library: &Library, probe: &Value) {
    let id = Uuid::parse_str(probe["item"].as_str().expect("item")).expect("uuid");
    let item = library.item(id).expect("probe item in the tree");
    assert_eq!(
        item.sale_price,
        probe["sale_price"].as_i64().expect("sale_price") as i32,
        "sale_price"
    );
    assert_eq!(
        item.sale_type,
        probe["sale_type"].as_i64().expect("sale_type") as i32,
        "sale_type"
    );
    assert_eq!(
        item.group_id.to_string(),
        probe["group_id"].as_str().expect("group_id")
    );
    assert_eq!(
        item.group_owned,
        probe["group_owned"].as_bool().expect("group_owned")
    );
    assert_eq!(
        probe["experience_id"].as_str().expect("experience_id"),
        "00000000-0000-0000-0000-000000000000",
        "the pin's ExperienceID is the constructor default the loader does not model"
    );
    assert_eq!(
        probe["creator_data"].as_str().expect("creator_data"),
        "",
        "the pin's CreatorData is the constructor default the loader does not model"
    );
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_secs() as i32;
    assert!(
        (item.creation_date - now).abs() < 300,
        "creation_date {} is not near the loader's clock {now}",
        item.creation_date
    );
}

fn check_probes(library: &Library, probes: &Value) {
    let probes = probes.as_array().expect("probes array");
    assert_eq!(probes.len(), 6, "the oracle records six probes");
    for probe in probes {
        let name = probe["name"].as_str().expect("probe name");
        match name {
            "multiple_items_empty"
            | "multiple_items_zero"
            | "multiple_items_root"
            | "multiple_items_filter"
            | "multiple_items_order" => {
                let ids = parse_ids(&probe["ids"]);
                assert_eq!(
                    probe_returned(library, &ids),
                    probe["returned"],
                    "probe {name}"
                );
            }
            "item_defaults" => check_item_defaults(library, probe),
            other => panic!("unknown probe {other}"),
        }
    }
}

/// Every item's `CreationDate` is the wall clock at load; the digest
/// leaves it out and both sides assert it is near their own clock.
fn check_creation_dates(library: &Library) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_secs() as i32;
    for item in items_in_order(library) {
        assert!(
            (item.creation_date - now).abs() < 300,
            "item {} creation_date {} is not near the loader's clock {now}",
            item.id,
            item.creation_date
        );
    }
}

fn load_fixture() -> Value {
    let path = fixture_path();
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("could not read {}: {error}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// The reference root the way the loader's own shipped-library test reads
/// it: `FERROAN_REF`, else `~/Git/reference`.
fn reference_root() -> Option<PathBuf> {
    let set = std::env::var("FERROAN_REF")
        .ok()
        .filter(|value| !value.is_empty());
    let path = if let Some(value) = set {
        if let Some(rest) = value.strip_prefix("~/") {
            std::env::var_os("HOME")
                .or_else(|| std::env::var_os("USERPROFILE"))
                .map(PathBuf::from)?
                .join(rest)
        } else {
            PathBuf::from(value)
        }
    } else {
        let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?;
        PathBuf::from(home).join("Git/reference")
    };
    path.is_dir().then_some(path)
}

fn checkout_head(checkout: &Path) -> Option<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(checkout)
        .args(["rev-parse", "HEAD"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (text.len() == 40 && text.bytes().all(|byte| byte.is_ascii_hexdigit())).then_some(text)
}

/// The control file of a reference root, when the checkout is there.
fn control_file(root: &Path) -> Option<PathBuf> {
    let path = root.join(
        "OpenSim-Tranquillity/Source/OpenSim.Services.InventoryService/AppData/inventory/Libraries.xml",
    );
    path.is_file().then_some(path)
}

/// Compare one recorded folder against the loader's tree, field by field.
fn assert_folder(library: &Library, recorded: &Value, label: &str) {
    let id = Uuid::parse_str(recorded["id"].as_str().expect("folder id")).expect("uuid");
    let got = folder_record(library, id);
    for field in [
        "id", "parent", "name", "type", "version", "owner", "children", "items",
    ] {
        assert_eq!(got[field], recorded[field], "{label}: {field}");
    }
}

fn assert_item(library: &Library, recorded: &Value, label: &str) {
    let id = Uuid::parse_str(recorded["id"].as_str().expect("item id")).expect("uuid");
    let item = library
        .item(id)
        .unwrap_or_else(|| panic!("{label}: item {id} is missing"));
    let got = item_record(item);
    for (field, expected) in recorded.as_object().expect("item object") {
        assert_eq!(got[field.as_str()], *expected, "{label}: {field}");
    }
    assert_eq!(
        got.as_object().expect("record").len(),
        recorded.as_object().expect("object").len()
    );
}

/// The committed fixture against the loader, when the checkout stands at
/// the pin the fixture records. Ordinary CI has no checkout and skips with
/// the printed reason, the way the loader's own shipped-library test does.
#[test]
fn library_tree_replays_the_recorded_pin() {
    let fixture = load_fixture();
    assert_eq!(
        fixture["form"].as_str().expect("form"),
        FORM,
        "the fixture records another canonical form"
    );
    let pin = fixture["pin"].as_str().expect("pin").to_string();
    let Some(root) = reference_root() else {
        eprintln!("reference checkout not found; the recorded library tree was not replayed");
        return;
    };
    let checkout = root.join("OpenSim-Tranquillity");
    match checkout_head(&checkout) {
        Some(head) if head == pin => {}
        Some(head) => {
            eprintln!(
                "OpenSim-Tranquillity is at {head}, the fixture records {pin}; the recorded library tree was not replayed"
            );
            return;
        }
        None => {
            eprintln!("could not read the revision; the recorded library tree was not replayed");
            return;
        }
    }
    let control = control_file(&root).expect("control file");
    let library = Library::open(
        &control,
        fixture["library_name"].as_str().expect("library_name"),
    )
    .expect("the shipped library loads");

    assert_eq!(
        digest(&library),
        fixture["digest"].as_str().expect("digest"),
        "the canonical tree differs from the recorded digest"
    );
    let order = traversal(&library);
    assert_eq!(
        order.len(),
        fixture["counts"]["folders"].as_i64().expect("folders") as usize,
        "folder count"
    );
    assert_eq!(
        items_in_order(&library).len(),
        fixture["counts"]["items"].as_i64().expect("items") as usize,
        "item count"
    );

    for case in fixture["cases"]["folders"]
        .as_array()
        .expect("case folders")
    {
        assert_folder(&library, case, "case folder");
    }
    for case in fixture["cases"]["items"].as_array().expect("case items") {
        assert_item(&library, case, "case item");
    }
    check_probes(&library, &fixture["cases"]["probes"]);
    check_creation_dates(&library);
}

/// The loader's whole tree against the pin's live `GetAllFolders` and
/// `GetMultipleItems` answers: every folder and item in the pin's order,
/// every field, plus the probes and the committed fixture's digest so a
/// drifted fixture cannot pass silently. `cargo xtask library compare`
/// sets the gate; ordinary runs skip with the printed reason.
#[test]
fn library_tree_matches_the_oracle() {
    let oracle = std::env::var("FERROAN_LIBRARY_ORACLE").unwrap_or_default();
    let reference = std::env::var("FERROAN_LIBRARY_REF").unwrap_or_default();
    if oracle.is_empty()
        || reference.is_empty()
        || std::env::var("FERROAN_LIBRARY_CROSS").ok().as_deref() != Some("1")
    {
        eprintln!(
            "FERROAN_LIBRARY_ORACLE, FERROAN_LIBRARY_REF or FERROAN_LIBRARY_CROSS is unset; \
             the library tree was not compared with the oracle"
        );
        return;
    }
    let fixture = load_fixture();
    let pin = fixture["pin"].as_str().expect("pin").to_string();
    let control = control_file(Path::new(&reference))
        .unwrap_or_else(|| panic!("the prepared checkout has no control file under {reference}"));
    if let Some(head) = checkout_head(&Path::new(&reference).join("OpenSim-Tranquillity")) {
        assert_eq!(head, pin, "the oracle ran against another revision");
    }

    let output = Command::new("dotnet")
        .arg(&oracle)
        .args(["dump", &pin])
        .arg(&control)
        .env("DOTNET_NOLOGO", "1")
        .env("DOTNET_CLI_TELEMETRY_OPTOUT", "1")
        .output()
        .expect("dotnet");
    assert!(
        output.status.success(),
        "the oracle failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let recorded: Value = serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|error| panic!("the oracle wrote no JSON: {error}"));
    assert_eq!(recorded["form"].as_str().expect("form"), FORM);
    assert_eq!(
        recorded["digest"].as_str().expect("digest"),
        fixture["digest"].as_str().expect("digest"),
        "the live pin and the committed fixture disagree; regenerate on purpose"
    );

    let library = Library::open(
        &control,
        fixture["library_name"].as_str().expect("library_name"),
    )
    .expect("the shipped library loads");

    // The whole tree, in the pin's order, field by field.
    let recorded_folders = recorded["folders"].as_array().expect("folders array");
    let order = traversal(&library);
    assert_eq!(
        recorded_folders.len(),
        order.len(),
        "folder count: the pin recorded {}, the loader walked {}",
        recorded_folders.len(),
        order.len()
    );
    assert_eq!(
        recorded["counts"]["folders"].as_i64().expect("folders"),
        order.len() as i64
    );
    for (position, recorded_folder) in recorded_folders.iter().enumerate() {
        assert_folder(
            &library,
            recorded_folder,
            &format!("folder {} of {}", position, recorded_folders.len()),
        );
        assert_eq!(
            recorded_folder["id"].as_str().expect("id"),
            order[position].to_string(),
            "folder {} is not in the pin's order",
            position
        );
    }

    let recorded_items = recorded["items"].as_array().expect("items array");
    let mine = items_in_order(&library);
    assert_eq!(
        recorded_items.len(),
        mine.len(),
        "item count: the pin recorded {}, the loader collected {}",
        recorded_items.len(),
        mine.len()
    );
    assert_eq!(
        recorded["counts"]["items"].as_i64().expect("items"),
        mine.len() as i64
    );
    for (position, recorded_item) in recorded_items.iter().enumerate() {
        assert_eq!(
            recorded_item["id"].as_str().expect("id"),
            mine[position].id.to_string(),
            "item {} is not in the pin's order",
            position
        );
        assert_item(
            &library,
            recorded_item,
            &format!("item {} of {}", position, recorded_items.len()),
        );
    }

    assert_eq!(
        digest(&library),
        recorded["digest"].as_str().expect("digest")
    );
    check_probes(&library, &recorded["probes"]);
    check_creation_dates(&library);
}

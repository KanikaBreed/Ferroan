// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The fixture replay's doubles: an in-memory inventory service that runs the
//! pin's `XInventoryService` checks and column round trip, a recording stub
//! for the request-level run, the account and authentication stand-in, and the
//! minted-id tokenizer.
//!
//! `MemoryInventory` reproduces what the comparison reads back: the root
//! folder rule, the content order, the `AddFolder` refusals with their
//! `[XINVENTORY]` warnings, and the creator identification join the pin's
//! `ConvertFromOpenSim`/`ConvertToOpenSim` pair performs, which turns a stored
//! `id;data` into `id` plus `data;Unknown User` when the data has no name.
//! `RecordingInventory` logs every `AddFolder`/`AddItem` argument before the
//! inner store sees it, and refuses the item names a case lists.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use uuid::Uuid;

use super::{
    FOLDER_TYPE_NONE, IarAccounts, IarAssetStore, IarContent, IarFolder, IarInventory, IarItem,
    IarSaveInventory, IarStoredAsset, IarUser, Notice, md5_hex,
};

/// The root folder name `GetRootFolder` looks for.
const ROOT_FOLDER_NAME: &str = "My Inventory";
/// The name the creator round trip supplies when the identification carries
/// no name part.
const UNKNOWN_USER: &str = "Unknown User";

/// The limit counters are process-global, and the tests in this module and in
/// `load` and `ospa` trip the same ids. One guard for all of them, so two
/// tests that assert a delta on one id cannot run at once. A test that fails
/// while holding it must not poison the others, so every lock takes the inner
/// value past a poison.
pub(super) static LIMIT_TEST: Mutex<()> = Mutex::new(());

/// The `ferroan_limit_hits_total` value `ferroan_diag` reports for one id and
/// action. An id no test has tripped reads 0.
pub(super) fn limit_hits(id: &str, action: &str) -> u64 {
    let prefix = format!("ferroan_limit_hits_total{{limit=\"{id}\",action=\"{action}\"}} ");
    ferroan_diag::metrics()
        .lines()
        .find_map(|line| line.strip_prefix(&prefix)?.parse().ok())
        .unwrap_or(0)
}

/// One row of the canonical tree dump: a folder, then its items, then its
/// child folders, recursively.
#[derive(Clone, Debug)]
pub(super) enum DumpRow {
    Folder {
        id: Uuid,
        name: String,
        folder_type: i16,
        parent: Uuid,
        version: u16,
    },
    Item {
        id: Uuid,
        folder: Uuid,
        name: String,
        description: String,
        inv_type: i32,
        asset_id: Uuid,
        asset_type: i32,
        sale_type: u8,
        sale_price: i32,
        base_permissions: u32,
        current_permissions: u32,
        everyone_permissions: u32,
        next_permissions: u32,
        group_permissions: u32,
        group_id: Uuid,
        group_owned: bool,
        flags: u32,
        creation_date: i32,
        experience_id: Uuid,
        creator_id: Option<String>,
        creator_data: String,
    },
}

/// The in-memory inventory service, with the pin's checks and round trip.
pub(super) struct MemoryInventory {
    folders: Vec<IarFolder>,
    items: Vec<IarItem>,
    accounts: Vec<IarUser>,
    /// `parent` to the rows of `folders` naming it, in storage order.
    ///
    /// The production service answers `GetFolderContent` with a query on the
    /// parent column and not by reading every folder the inventory holds, and
    /// the scan this replaces was O(folders) per open: the save's walk opens
    /// one folder per node, so a tree of 65,536 children of one root cost 4.3e9
    /// comparisons and 46.64 seconds of one debug test, where the map answers
    /// it in a second. The rows come back in the same storage order, which is
    /// what the fixture's member order and the load's round trip both depend
    /// on, and `docs/found/Q684.md` carries the measurement.
    by_parent: HashMap<Uuid, Vec<usize>>,
}

impl MemoryInventory {
    pub fn new() -> MemoryInventory {
        MemoryInventory {
            folders: Vec::new(),
            items: Vec::new(),
            accounts: Vec::new(),
            by_parent: HashMap::new(),
        }
    }

    /// Seed a folder as the fixture's seed section lists it. Seeding writes
    /// the column directly; the pin's oracle seeds through `AddFolder`, which
    /// accepts every fixed-id folder the fixture uses.
    pub fn seed_folder(&mut self, folder: IarFolder) {
        self.by_parent
            .entry(folder.parent)
            .or_default()
            .push(self.folders.len());
        self.folders.push(folder);
    }

    /// Seed an item as the fixture's seed section lists it, and an account as
    /// the save's creator lookups resolve it. The pin's oracle seeds both
    /// through the service, which accepts every fixed-id row the fixture uses.
    pub fn seed_item(&mut self, item: IarItem) {
        self.items.push(item);
    }

    pub fn seed_account(&mut self, user: IarUser) {
        self.accounts.push(user);
    }

    /// The canonical dump from `root`: the folder row, its items in storage
    /// order, then each child folder's dump.
    pub fn dump(&self, root: &IarFolder) -> Vec<DumpRow> {
        let mut out = Vec::new();
        self.dump_folder(root, &mut out);
        out
    }

    fn dump_folder(&self, folder: &IarFolder, out: &mut Vec<DumpRow>) {
        out.push(DumpRow::Folder {
            id: folder.id,
            name: folder.name.clone(),
            folder_type: folder.folder_type,
            parent: folder.parent,
            version: folder.version,
        });
        for item in self.items.iter().filter(|item| item.folder == folder.id) {
            out.push(DumpRow::Item {
                id: item.id,
                folder: item.folder,
                name: item.name.clone(),
                description: item.description.clone(),
                inv_type: item.inv_type,
                asset_id: item.asset_id,
                asset_type: item.asset_type,
                sale_type: item.sale_type,
                sale_price: item.sale_price,
                base_permissions: item.base_permissions,
                current_permissions: item.current_permissions,
                everyone_permissions: item.everyone_permissions,
                next_permissions: item.next_permissions,
                group_permissions: item.group_permissions,
                group_id: item.group_id,
                group_owned: item.group_owned,
                flags: item.flags,
                creation_date: item.creation_date,
                experience_id: item.experience_id,
                creator_id: item.creator_id.clone(),
                creator_data: item.creator_data.clone(),
            });
        }
        for child in self
            .folders
            .iter()
            .filter(|child| child.parent == folder.id)
        {
            self.dump_folder(child, out);
        }
    }
}

impl IarInventory for MemoryInventory {
    fn get_root_folder(&mut self, user: Uuid) -> Option<IarFolder> {
        let candidates: Vec<IarFolder> = self
            .folders
            .iter()
            .filter(|folder| folder.owner == user && folder.parent.is_nil())
            .cloned()
            .collect();
        if candidates.is_empty() {
            return None;
        }
        candidates
            .iter()
            .find(|folder| folder.name == ROOT_FOLDER_NAME)
            .or_else(|| candidates.first())
            .cloned()
    }

    fn get_folder_content(&mut self, _owner: Uuid, folder: Uuid) -> IarContent {
        // The pin's `GetFolderContent` "disregards the principal and looks by
        // ID": the query names the parent folder only. The items are the ones
        // whose `folder` column names it, in storage order, as `GetFolderItems`
        // answers them too.
        IarContent {
            folders: self
                .by_parent
                .get(&folder)
                .map(|rows| rows.iter().map(|row| self.folders[*row].clone()).collect())
                .unwrap_or_default(),
            items: self
                .items
                .iter()
                .filter(|item| item.folder == folder)
                .cloned()
                .collect(),
        }
    }

    fn add_folder(&mut self, folder: &IarFolder, notices: &mut Vec<Notice>) -> bool {
        if self.folders.iter().any(|known| known.id == folder.id) {
            return false;
        }
        if folder.folder_type != FOLDER_TYPE_NONE {
            let Some(root) = self.get_root_folder(folder.owner) else {
                notices.push(Notice::warning(format!(
                    "[XINVENTORY]: Found no root folder for {0} in AddFolder() when looking for {1}",
                    folder.owner, folder.folder_type
                )));
                return false;
            };
            if folder.parent == root.id {
                let existing = self.folders.iter().any(|known| {
                    known.owner == root.owner
                        && known.parent == root.id
                        && known.folder_type == folder.folder_type
                });
                if existing {
                    notices.push(Notice::warning(format!(
                        "[XINVENTORY]: System folder of type {0} already exists when tried to add {1} to {2} for {3}",
                        folder.folder_type, folder.name, folder.parent, folder.owner
                    )));
                    return false;
                }
            }
        }
        self.by_parent
            .entry(folder.parent)
            .or_default()
            .push(self.folders.len());
        self.folders.push(folder.clone());
        true
    }

    fn add_item(&mut self, item: &IarItem, _notices: &mut Vec<Notice>) -> bool {
        // `AddItem` zeroes `ExperienceID` only when the service does not
        // accept experience links; the pin's default accepts them, so the
        // column stores what the deserializer parsed. The creator columns go
        // through the identification join and split.
        let mut stored = item.clone();
        let (creator_id, creator_data) = round_trip_identification(&identification(item));
        stored.creator_id = creator_id;
        stored.creator_data = creator_data;
        self.items.push(stored);
        true
    }
}

/// `InventoryItemBase.CreatorIdentification`'s getter.
fn identification(item: &IarItem) -> String {
    match (&item.creator_id, &item.creator_data) {
        (Some(id), data) if !data.is_empty() => format!("{id};{data}"),
        (Some(id), _) => id.clone(),
        (None, data) if !data.is_empty() => format!(";{data}"),
        (None, _) => String::new(),
    }
}

/// The setter `ConvertToOpenSim` runs on the stored column: an empty value
/// leaves the (null) creator id and clears the data; a value without `;` is
/// the creator id; otherwise the parts rebuild the data with the `Unknown
/// User` name the pin appends.
fn round_trip_identification(value: &str) -> (Option<String>, String) {
    if value.is_empty() {
        return (None, String::new());
    }
    if !value.contains(';') {
        return (Some(value.to_owned()), String::new());
    }
    let parts: Vec<&str> = value.split(';').collect();
    let mut data = String::from(parts.get(1).copied().unwrap_or(""));
    let name = parts.get(2).copied().unwrap_or(UNKNOWN_USER);
    data.push(';');
    data.push_str(name);
    (Some(parts[0].to_owned()), data)
}

/// One recorded service call of the request-level run.
#[derive(Clone, Debug)]
pub(super) enum CallRecord {
    Folder(IarFolder),
    Item(IarItem),
}

/// The request-level stub: it records every `AddFolder`/`AddItem` argument
/// before the inner store sees it, and refuses the listed item names.
pub(super) struct RecordingInventory {
    inner: MemoryInventory,
    pub calls: Vec<CallRecord>,
    pub refuse_items: Vec<String>,
}

impl RecordingInventory {
    pub fn new(folders: &[IarFolder], refuse_items: Vec<String>) -> RecordingInventory {
        let mut inner = MemoryInventory::new();
        for folder in folders {
            inner.seed_folder(folder.clone());
        }
        RecordingInventory {
            inner,
            calls: Vec::new(),
            refuse_items,
        }
    }
}

impl IarInventory for RecordingInventory {
    fn get_root_folder(&mut self, user: Uuid) -> Option<IarFolder> {
        self.inner.get_root_folder(user)
    }

    fn get_folder_content(&mut self, owner: Uuid, folder: Uuid) -> IarContent {
        self.inner.get_folder_content(owner, folder)
    }

    fn add_folder(&mut self, folder: &IarFolder, notices: &mut Vec<Notice>) -> bool {
        self.calls.push(CallRecord::Folder(folder.clone()));
        self.inner.add_folder(folder, notices)
    }

    fn add_item(&mut self, item: &IarItem, notices: &mut Vec<Notice>) -> bool {
        self.calls.push(CallRecord::Item(item.clone()));
        if self.refuse_items.contains(&item.name) {
            // The refusal is the stub's `StoreItem` false: nothing stores and
            // the service is silent, as the pin's is.
            return false;
        }
        self.inner.add_item(item, notices)
    }
}

/// The asset-service stand-in: it records every `Store` argument in call order,
/// as the oracle's `IAssetService` stub does. The pin discards `Store`'s answer
/// (`InventoryArchiveReadRequest.cs` 564), so this records and keeps nothing.
#[derive(Default)]
pub(super) struct RecordingAssets {
    pub stores: Vec<IarStoredAsset>,
}

impl RecordingAssets {
    pub fn new() -> RecordingAssets {
        RecordingAssets::default()
    }
}

impl IarAssetStore for RecordingAssets {
    fn store(&mut self, asset: &IarStoredAsset) {
        self.stores.push(asset.clone());
    }
}

/// The account and authentication stand-in: names resolve from the fixture's
/// seed, and the password check compares the MD5 the command presents.
pub(super) struct TestAccounts {
    users: Vec<IarUser>,
    passwords: Vec<(Uuid, String)>,
}

impl TestAccounts {
    pub fn new(users: Vec<IarUser>, passwords: Vec<(Uuid, String)>) -> TestAccounts {
        TestAccounts { users, passwords }
    }
}

impl IarSaveInventory for MemoryInventory {
    fn get_folder_items(&mut self, _owner: Uuid, folder: Uuid) -> Vec<IarItem> {
        self.items
            .iter()
            .filter(|item| item.folder == folder)
            .cloned()
            .collect()
    }

    fn get_account(&mut self, id: Uuid) -> Option<IarUser> {
        self.accounts.iter().find(|user| user.id == id).cloned()
    }
}

impl IarSaveInventory for RecordingInventory {
    fn get_folder_items(&mut self, owner: Uuid, folder: Uuid) -> Vec<IarItem> {
        self.inner.get_folder_items(owner, folder)
    }

    fn get_account(&mut self, id: Uuid) -> Option<IarUser> {
        self.inner.get_account(id)
    }
}

impl IarAccounts for TestAccounts {
    fn get_user_by_name(&mut self, first: &str, last: &str) -> Option<IarUser> {
        self.users
            .iter()
            .find(|user| user.first == first && user.last == last)
            .cloned()
    }

    fn authenticate(&mut self, id: Uuid, encpass: &str) -> Result<String, String> {
        let stored = self
            .passwords
            .iter()
            .find(|(account, _)| *account == id)
            .map(|(_, raw)| md5_hex(raw));
        match stored {
            Some(raw) if raw == encpass => Ok("token".to_owned()),
            _ => Ok(String::new()),
        }
    }
}

/// Folds the ids the load mints into positional tokens: a seeded id stays
/// literal, and each minted id takes `<uuid:N>` in first-appearance order, so
/// a run's random ids compare against the fixture's structure alone.
pub(super) struct Tokenizer {
    seed: HashSet<Uuid>,
    map: HashMap<Uuid, String>,
}

impl Tokenizer {
    pub fn new(seed: &[Uuid]) -> Tokenizer {
        Tokenizer {
            seed: seed.iter().copied().collect(),
            map: HashMap::new(),
        }
    }

    pub fn fold(&mut self, id: Uuid) -> String {
        if self.seed.contains(&id) {
            return id.to_string();
        }
        if let Some(token) = self.map.get(&id) {
            return token.clone();
        }
        let token = format!("<uuid:{}>", self.map.len());
        self.map.insert(id, token.clone());
        token
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(id: u8, name: &str, parent: Uuid, folder_type: i16) -> IarFolder {
        IarFolder {
            id: Uuid::from_bytes([id; 16]),
            name: name.to_owned(),
            owner: Uuid::from_bytes([0xAA; 16]),
            folder_type,
            parent,
            version: 1,
        }
    }

    fn item(folder: Uuid, name: &str, creator_id: Option<&str>, creator_data: &str) -> IarItem {
        IarItem {
            folder,
            name: name.to_owned(),
            creator_id: creator_id.map(str::to_owned),
            creator_data: creator_data.to_owned(),
            ..IarItem::blank(1_700_000_000)
        }
    }

    #[test]
    fn the_creator_round_trip_appends_the_unknown_user_name() {
        // `id;data` stores, and the split rebuilds the data with the pin's
        // appended name.
        let mut inventory = MemoryInventory::new();
        let root = folder(1, "My Inventory", Uuid::nil(), 8);
        inventory.seed_folder(root.clone());
        let plain = item(
            root.id,
            "plain",
            Some("11111111-1111-4111-8111-111111111111"),
            "",
        );
        let joined = item(
            root.id,
            "joined",
            Some("22222222-2222-4222-8222-222222222222"),
            "url",
        );
        let named = item(
            root.id,
            "named",
            Some("33333333-3333-4333-8333-333333333333"),
            "url;name",
        );
        let mut notices = Vec::new();
        assert!(inventory.add_item(&plain, &mut notices));
        assert!(inventory.add_item(&joined, &mut notices));
        assert!(inventory.add_item(&named, &mut notices));
        let dump = inventory.dump(&root);
        let DumpRow::Item {
            creator_id,
            creator_data,
            ..
        } = &dump[1]
        else {
            panic!("expected an item row");
        };
        assert_eq!(
            creator_id.as_deref(),
            Some("11111111-1111-4111-8111-111111111111")
        );
        assert_eq!(creator_data, "");
        let DumpRow::Item { creator_data, .. } = &dump[2] else {
            panic!("expected an item row");
        };
        assert_eq!(creator_data, "url;Unknown User");
        let DumpRow::Item {
            creator_id,
            creator_data,
            ..
        } = &dump[3]
        else {
            panic!("expected an item row");
        };
        assert_eq!(
            creator_id.as_deref(),
            Some("33333333-3333-4333-8333-333333333333")
        );
        assert_eq!(creator_data, "url;name");
    }

    #[test]
    fn add_folder_refusals_warn_as_the_pin_warns() {
        let owner = Uuid::from_bytes([0xAA; 16]);
        let mut inventory = MemoryInventory::new();
        let root = folder(1, "My Inventory", Uuid::nil(), 8);
        inventory.seed_folder(root.clone());
        // `GetFolder` queries by folder id alone, so a known id refuses
        // without a warning.
        let mut notices = Vec::new();
        let duplicate = folder(1, "My Inventory", Uuid::nil(), 8);
        assert!(!inventory.add_folder(&duplicate, &mut notices));
        assert!(notices.is_empty());
        // A second system folder of the type under the root warns.
        let outfits = folder(3, "My Outfits", root.id, 48);
        assert!(inventory.add_folder(&outfits, &mut notices));
        let second = folder(4, "Other Outfits", root.id, 48);
        assert!(!inventory.add_folder(&second, &mut notices));
        assert_eq!(
            notices[0].message,
            format!(
                "[XINVENTORY]: System folder of type 48 already exists when tried to add Other Outfits to {} for {}",
                root.id, owner
            )
        );
        // A non-system folder stores without any check.
        let plain = folder(5, "Loot", root.id, -1);
        assert!(inventory.add_folder(&plain, &mut notices));
        assert_eq!(notices.len(), 1);
    }

    #[test]
    fn the_root_folder_rule_prefers_the_named_one() {
        let mut inventory = MemoryInventory::new();
        let first = folder(1, "Not Root", Uuid::nil(), 8);
        let first_id = first.id;
        let first_owner = first.owner;
        let named = folder(2, "My Inventory", Uuid::nil(), 8);
        let named_id = named.id;
        inventory.seed_folder(first);
        inventory.seed_folder(named.clone());
        assert_eq!(
            inventory.get_root_folder(named.owner).map(|root| root.id),
            Some(named_id)
        );
        let mut other = MemoryInventory::new();
        other.seed_folder(folder(1, "Not Root", Uuid::nil(), 8));
        assert_eq!(
            other.get_root_folder(first_owner).map(|root| root.id),
            Some(first_id)
        );
        assert!(other.get_root_folder(Uuid::nil()).is_none());
    }

    #[test]
    fn the_tokenizer_keeps_seeds_literal_and_numbers_the_minted() {
        let seed = Uuid::from_bytes([1; 16]);
        let minted = Uuid::from_bytes([2; 16]);
        let mut tokenizer = Tokenizer::new(&[seed]);
        assert_eq!(tokenizer.fold(seed), seed.to_string());
        assert_eq!(tokenizer.fold(minted), "<uuid:0>");
        assert_eq!(tokenizer.fold(minted), "<uuid:0>");
        assert_eq!(tokenizer.fold(Uuid::from_bytes([3; 16])), "<uuid:1>");
    }
}

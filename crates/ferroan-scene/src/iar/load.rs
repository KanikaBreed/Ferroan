// Copyright (c) Contributors, http://opensimulator.org/
// See CONTRIBUTORS.TXT for a full list of copyright holders.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions are met:
//     * Redistributions of source code must retain the above copyright
//       notice, this list of conditions and the following disclaimer.
//     * Redistributions in binary form must reproduce the above copyright
//       notice, this list of conditions and the following disclaimer in the
//       documentation and/or other materials provided with the distribution.
//     * Neither the name of the OpenSimulator Project nor the
//       names of its contributors may be used to endorse or promote products
//       derived from this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE DEVELOPERS ``AS IS'' AND ANY
// EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED
// WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
// DISCLAIMED. IN NO EVENT SHALL THE CONTRIBUTORS BE LIABLE FOR ANY
// DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES
// (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES;
// LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND
// ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
// (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
// SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.CoreModules/Avatar/Inventory/Archiver/InventoryArchiveReadRequest.cs
//     (Execute 182-248, ReplicateArchivePathToUserInventory 269-291,
//      ResolveDestinationFolder 313-369, CreateFoldersForPath 389-428,
//      LoadItem 437-488, LoadAsset 496-567, LoadControlFile 574-592,
//      LoadInventoryFile 600-640, LoadInventoryLinks 642-665,
//      LoadAssetFile 671-696)
//   Source/OpenSim.Framework.Serialization/ArchiveConstants.cs
//     (CONTROL_FILE_PATH, ASSETS_PATH, INVENTORY_PATH, ASSET_EXTENSION_SEPARATOR,
//      EXTENSION_TO_ASSET_TYPE)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! `InventoryArchiveReadRequest.Execute`: the archive walk, the folder
//! replication, the item load and the deferred link load.
//!
//! The pin's `ControlFileLoaded` is set in the constructor, so both
//! "does not list archive.xml before" checks are dead code here and are not
//! carried. The two order checks that do run refuse the load: an `assets/`
//! member before any `inventory/` member, and an `inventory/` member after any
//! `assets/` member. A mid-load throw leaves the placements made before it, as
//! the pin's catch does.
//!
//! Q682 stores no asset body: `LoadAsset` runs as far as the path analysis and
//! the counters, and a passing analysis counts as a restore because the pin's
//! `Store` never fails. The object-asset creator rewrite behind
//! `AssetType.Object` is Q686.

use std::collections::{HashMap, HashSet};

use ferroan_diag::{
    IAR_CONTROL_BYTES, IAR_ITEM_BYTES, IAR_LINK_BYTES, IAR_LOAD_FOLDERS, IAR_LOAD_ITEMS, Kind,
    refuse,
};
use flate2::read::MultiGzDecoder;
use uuid::Uuid;

use super::items;
use super::ospa::{self, OspaNotices};
use super::path;
use super::{
    ASSET_TYPE_LINK, ASSETS_PATH, CONTROL_FILE_PATH, FOLDER_TYPE_MY_OUTFITS, FOLDER_TYPE_NONE,
    FOLDER_TYPE_OUTFIT, INVENTORY_PATH, IarAccounts, IarFolder, IarInventory, IarItem, IarUser,
    Level, LoadError, LoadedNode, MAX_CONTROL_BYTES, MAX_ITEM_BYTES, MAX_LINK_BYTES,
    MAX_LOAD_FOLDERS, MAX_LOAD_ITEMS, NodeKind, Notice, ascii_decode, iar_caps,
};

/// `GZipStream`'s refusal of input whose magic is not a gzip header. Input
/// shorter than two bytes reads as the end of the stream in the pin, so it
/// reaches the walk as zero members.
const UNSUPPORTED_COMPRESSION: &str =
    "The archive entry was compressed using an unsupported compression method.";
/// `MAX_MAJOR_VERSION`.
const MAX_MAJOR: i32 = 1;
/// The null-reference message the pin's `Attribute(...).Value` throws.
const NULL_REFERENCE: &str = "Object reference not set to an instance of an object.";
/// The integer-overflow message `int.Parse` throws.
const OVERFLOW: &str = "Value was either too large or too small for an Int32.";

/// Everything one `Execute` accumulates: the pin's request fields.
pub(super) struct State {
    pub merge: bool,
    pub user: IarUser,
    /// `m_resolvedFolders`: archive path to the folder it resolved to.
    pub resolved: HashMap<String, IarFolder>,
    /// `m_loadedNodes`, in insertion order, with the key set beside it.
    pub loaded_nodes: Vec<LoadedNode>,
    loaded_ids: HashSet<Uuid>,
    /// `m_itemIDs`: the archived item id to the new one.
    pub item_ids: HashMap<Uuid, Uuid>,
    /// `m_invLinks`, in load order.
    inv_links: Vec<IarItem>,
    /// `m_invLinksFolders`.
    inv_links_folders: HashMap<Uuid, IarFolder>,
    /// `m_successfulAssetRestores` and `m_failedAssetRestores`.
    pub assets_ok: u64,
    pub assets_failed: u64,
    /// `m_successfulItemRestores`.
    pub items_ok: i32,
    /// `m_assetsLoaded` and `m_inventoryNodesLoaded`.
    pub assets_loaded: bool,
    pub inventory_nodes_loaded: bool,
    /// The placement caps' counters: `AddFolder` and `AddItem` attempts.
    pub folder_adds: u64,
    pub item_adds: u64,
    /// The bytes the deferred-link buffer retains across the walk, charged
    /// from each link item's own text when the walk pushes it, against
    /// `iar.link-bytes`. One per load, so the ceiling is on the whole load's
    /// retention: the member caps bound one link and `iar.members` bounds
    /// their count, and neither bounds the product.
    pub link_bytes: u64,
    /// The OSPA warnings the walk has retained, against `iar.ospa-notice-bytes`.
    /// One per load, so the ceiling is on the whole load's retention and not on
    /// one item's: the placement caps bound the items and not their notices.
    ospa_notices: OspaNotices,
}

impl State {
    pub fn new(merge: bool, user: IarUser) -> State {
        State {
            merge,
            user,
            resolved: HashMap::new(),
            loaded_nodes: Vec::new(),
            loaded_ids: HashSet::new(),
            item_ids: HashMap::new(),
            inv_links: Vec::new(),
            inv_links_folders: HashMap::new(),
            assets_ok: 0,
            assets_failed: 0,
            items_ok: 0,
            assets_loaded: false,
            inventory_nodes_loaded: false,
            folder_adds: 0,
            item_adds: 0,
            link_bytes: 0,
            ospa_notices: OspaNotices::default(),
        }
    }

    fn push_loaded(&mut self, node: LoadedNode) {
        if self.loaded_ids.insert(node.id) {
            self.loaded_nodes.push(node);
        }
    }
}

/// What [`execute`] finished with.
#[derive(Debug)]
pub(super) enum ExecuteOutcome {
    /// The walk, the link load and the success line all ran; the item count
    /// the event carries.
    Completed(i32),
    /// The inventory path resolved to nothing: `Execute` returned before the
    /// event, and no member was read.
    Skipped,
}

/// `Execute`'s try block. `state` keeps the partial placement a throw leaves.
pub(super) fn execute(
    bytes: &[u8],
    inv_path: &str,
    state: &mut State,
    inventory: &mut impl IarInventory,
    accounts: &mut impl IarAccounts,
    notices: &mut Vec<Notice>,
) -> Result<ExecuteOutcome, LoadError> {
    let candidates = path::find_user_folders_by_path(inventory, state.user.id, inv_path);
    let Some(root) = candidates.into_iter().next() else {
        notices.push(Notice::new(
            Level::Error,
            format!("[INVENTORY ARCHIVER]: Inventory path {inv_path} does not exist"),
        ));
        return Ok(ExecuteOutcome::Skipped);
    };

    let reader = archive_reader(bytes)?;
    let mut session = crate::oar::tar::Session::with_caps(reader, iar_caps());
    while let Some(member) = session.next_member().map_err(LoadError::new)? {
        let p = member.path.clone();
        let is_dir = member.kind == crate::oar::tar::TYPE_DIRECTORY;
        // The per-class caps refuse before the body is read: the control
        // file and an `inventory/` member are read whole, decoded and parsed
        // into trees, and the generic member cap is far above what either
        // needs.
        class_limit(&p, member.size)?;
        // `ReadEntry` reads every member into memory, kept members and ignored
        // ones alike, so every body is charged here.
        let data = session.read_body().map_err(LoadError::new)?;
        if p == CONTROL_FILE_PATH {
            load_control_file(&data, notices)?;
        } else if p.starts_with(ASSETS_PATH) {
            load_asset_file(&p, notices, state)?;
        } else if p.starts_with(INVENTORY_PATH) {
            load_inventory_file(
                &p, is_dir, &data, &root, state, inventory, accounts, notices,
            )?;
        }
    }
    load_inventory_links(state, inventory, notices)?;
    notices.push(Notice::new(
        Level::Debug,
        format!(
            "[INVENTORY ARCHIVER]: Successfully loaded {0} assets with {1} failures",
            state.assets_ok, state.assets_failed
        ),
    ));
    Ok(ExecuteOutcome::Completed(state.items_ok))
}

/// The IAR per-class caps: `archive.xml` under `iar.control-bytes` and an
/// `inventory/` member under `iar.item-bytes`, refused on the declared size
/// before the body is read. A negative size is left for the read, which
/// reports the pin's count text, as the OAR walk's `kept_limit` leaves it.
/// Other paths, `assets/` included, carry no class cap: Q682 retains no
/// asset body and the generic `iar.member-bytes` bounds every one.
fn class_limit(path: &str, size: i32) -> Result<(), LoadError> {
    if size < 0 {
        return Ok(());
    }
    let declared = u64::from(size as u32);
    let (id, cap) = if path == CONTROL_FILE_PATH {
        (IAR_CONTROL_BYTES, MAX_CONTROL_BYTES)
    } else if path.starts_with(INVENTORY_PATH) {
        (IAR_ITEM_BYTES, MAX_ITEM_BYTES)
    } else {
        return Ok(());
    };
    if declared > cap {
        return Err(refuse_load(id, cap, declared));
    }
    Ok(())
}

/// The gzip stream over the archive bytes. A magic that is not a gzip header
/// is the pin's `InvalidDataException` at the first read; input shorter than
/// two bytes is the end of the stream.
fn archive_reader(bytes: &[u8]) -> Result<MultiGzDecoder<&[u8]>, LoadError> {
    if bytes.len() > 1 && !bytes.starts_with(&[0x1f, 0x8b]) {
        return Err(LoadError::new(UNSUPPORTED_COMPRESSION));
    }
    if bytes.len() < 2 {
        // The pin reads the empty and one-byte inputs as the end of the
        // stream; a truncated header past two bytes fails in the decoder with
        // Ferroan's own text, which the fixtures do not compare.
        return Ok(MultiGzDecoder::new(&[][..]));
    }
    Ok(MultiGzDecoder::new(bytes))
}

/// `LoadControlFile`. The document parses over the pin's ASCII decode; a
/// malformed document's message carries a line and a position this port cannot
/// reproduce, so those cases fail the load without the pin's exact text.
fn load_control_file(data: &[u8], notices: &mut Vec<Notice>) -> Result<(), LoadError> {
    let text = ascii_decode(data);
    let root = ferroan_llsd::xml::parse_document(&text)
        .map_err(|error| LoadError::document(error.to_string()))?;
    if root.name != "archive" {
        return Err(LoadError::new(NULL_REFERENCE));
    }
    // The pin reads and parses the two attributes in turn: a missing major
    // attribute or a bad major value fails before the minor is read.
    let major_text = root
        .attr("major_version")
        .ok_or(LoadError::new(NULL_REFERENCE))?;
    let major = parse_control_int(major_text)?;
    let minor_text = root
        .attr("minor_version")
        .ok_or(LoadError::new(NULL_REFERENCE))?;
    let minor = parse_control_int(minor_text)?;
    if major > MAX_MAJOR {
        return Err(LoadError::new(format!(
            "The IAR you are trying to load has major version number of {major} but this version of OpenSim can only load IARs with major version number {MAX_MAJOR} and below"
        )));
    }
    notices.push(Notice::new(
        Level::Information,
        format!("[INVENTORY ARCHIVER]: Loading IAR with version {major}.{minor}"),
    ));
    Ok(())
}

/// `int.Parse` with the default styles: trimmed, an optional sign, digits,
/// and `Int32` range. The failure keeps the pin's exception message, with the
/// original untrimmed text the pin's `FormatException` carries.
fn parse_control_int(text: &str) -> Result<i32, LoadError> {
    if let Some(value) = items::dot_net_int(text) {
        return Ok(value);
    }
    let trimmed = text.trim();
    let digits = trimmed
        .strip_prefix('-')
        .or_else(|| trimmed.strip_prefix('+'))
        .unwrap_or(trimmed);
    if !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(LoadError::new(OVERFLOW));
    }
    Err(LoadError::new(format!(
        "The input string '{text}' was not in a correct format."
    )))
}

/// `LoadInventoryFile`. The arguments ride the pin's own split: the member,
/// the walk's state, and the three services and notice list the request
/// carries as fields.
#[allow(clippy::too_many_arguments)]
fn load_inventory_file(
    p: &str,
    is_dir: bool,
    data: &[u8],
    root: &IarFolder,
    state: &mut State,
    inventory: &mut impl IarInventory,
    accounts: &mut impl IarAccounts,
    notices: &mut Vec<Notice>,
) -> Result<(), LoadError> {
    if state.assets_loaded {
        return Err(LoadError::new(format!(
            "The IAR you are trying to load does not list all {INVENTORY_PATH} before {ASSETS_PATH}.  Aborting load"
        )));
    }
    let mut relative = &p[INVENTORY_PATH.len()..];
    if !is_dir {
        // `path.Remove(path.LastIndexOf('/') + 1)`: the directory part with
        // its trailing slash, or the empty path when the member sits directly
        // under `inventory/`.
        relative = match relative.rfind('/') {
            Some(index) => &relative[..=index],
            None => "",
        };
    }
    let found = replicate_archive_path(relative, root, state, inventory, notices)?;
    if !is_dir {
        let item = load_item(data, &found, state, inventory, accounts, notices)?;
        if let Some(item) = item {
            state.items_ok += 1;
            if !state.loaded_ids.contains(&found.id) {
                state.push_loaded(LoadedNode {
                    id: found.id,
                    kind: NodeKind::Item,
                    name: item.name.clone(),
                });
            }
        }
    }
    state.inventory_nodes_loaded = true;
    Ok(())
}

/// `ReplicateArchivePathToUserInventory`. The returned folder is the resolved
/// one, not the deepest created: an item whose directory member never came
/// lands in the root while its chain is created empty, exactly as the pin's
/// `return destFolder` does.
fn replicate_archive_path(
    iar_path: &str,
    root: &IarFolder,
    state: &mut State,
    inventory: &mut impl IarInventory,
    notices: &mut Vec<Notice>,
) -> Result<IarFolder, LoadError> {
    let mut existing = iar_path.to_string();
    let dest = resolve_destination_folder(&mut existing, root, state, inventory)?;
    // `iarPath.Substring(iarPathExisting.Length)`. `existing` only ever
    // shrinks or matches a cache key built from this path, so the strip always
    // fits; the empty remainder is the reading of an impossible case.
    let to_create = iar_path.strip_prefix(existing.as_str()).unwrap_or("");
    create_folders_for_path(&dest, &existing, to_create, state, inventory, notices)?;
    Ok(dest)
}

/// `ResolveDestinationFolder`.
fn resolve_destination_folder(
    archive_path: &mut String,
    root: &IarFolder,
    state: &mut State,
    inventory: &mut impl IarInventory,
) -> Result<IarFolder, LoadError> {
    while !archive_path.is_empty() {
        if let Some(found) = state.resolved.get(archive_path) {
            return Ok(found.clone());
        }
        if state.merge {
            // The pin strips the `__uuid` suffixes and looks the plain path up
            // in the user's inventory; a component without the suffix throws
            // inside `ExtractPlainPathFromIarPath`.
            let plain = path::extract_plain_path_from_iar_path(archive_path)?;
            let candidates = path::find_user_folders_by_path(inventory, state.user.id, &plain);
            if let Some(found) = candidates.into_iter().next() {
                state.resolved.insert(archive_path.clone(), found.clone());
                return Ok(found);
            }
        }
        // Don't include the last slash so find the penultimate one.
        let penultimate =
            path::last_index_of_from(archive_path, '/', archive_path.chars().count() as isize - 2)?;
        match penultimate {
            Some(index) => {
                let chars: Vec<char> = archive_path.chars().collect();
                *archive_path = chars[..index + 1].iter().collect();
            }
            None => {
                *archive_path = String::new();
                return Ok(root.clone());
            }
        }
    }
    Ok(root.clone())
}

/// `CreateFoldersForPath`.
fn create_folders_for_path(
    parent: &IarFolder,
    iar_path_existing: &str,
    to_create: &str,
    state: &mut State,
    inventory: &mut impl IarInventory,
    notices: &mut Vec<Notice>,
) -> Result<(), LoadError> {
    let mut dest = parent.clone();
    let mut existing = iar_path_existing.to_string();
    for (index, part) in to_create
        .split('/')
        .filter(|part| !part.is_empty())
        .enumerate()
    {
        // A component without the separator is not a node name: it is skipped
        // without being created or recorded.
        let Some(separator) = part.rfind("__") else {
            continue;
        };
        let name = path::unescape_archive_path(&part[..separator]);
        let new_id = Uuid::new_v4();
        let folder_type = if dest.folder_type == FOLDER_TYPE_MY_OUTFITS {
            FOLDER_TYPE_OUTFIT
        } else {
            FOLDER_TYPE_NONE
        };
        let folder = IarFolder {
            id: new_id,
            name,
            owner: state.user.id,
            folder_type,
            parent: dest.id,
            version: 1,
        };
        if state.folder_adds >= MAX_LOAD_FOLDERS {
            return Err(refuse_load(
                IAR_LOAD_FOLDERS,
                MAX_LOAD_FOLDERS,
                state.folder_adds + 1,
            ));
        }
        state.folder_adds += 1;
        // The pin ignores what `AddFolder` returns here.
        inventory.add_folder(&folder, notices);
        existing.push_str(part);
        existing.push('/');
        notices.push(Notice::new(
            Level::Debug,
            format!("[INVENTORY ARCHIVER]: Created folder {existing} from IAR"),
        ));
        state.resolved.insert(existing.clone(), folder.clone());
        if index == 0 {
            state.push_loaded(LoadedNode {
                id: folder.id,
                kind: NodeKind::Folder,
                name: folder.name.clone(),
            });
        }
        dest = folder;
    }
    Ok(())
}

/// `LoadItem`. The `None` return is the deferred link.
fn load_item(
    data: &[u8],
    load_folder: &IarFolder,
    state: &mut State,
    inventory: &mut impl IarInventory,
    accounts: &mut impl IarAccounts,
    notices: &mut Vec<Notice>,
) -> Result<Option<IarItem>, LoadError> {
    let mut item = items::deserialize(data, notices)?;

    // Don't use the item ID that's in the file.
    let old_id = item.id;
    item.id = Uuid::new_v4();
    state.item_ids.insert(old_id, item.id);

    let resolved = ospa::resolve_ospa(
        item.creator_id.as_deref(),
        accounts,
        notices,
        &mut state.ospa_notices,
    )?;
    if resolved != Uuid::nil() {
        // Don't preserve the OSPA in the creator id; replace it with the UUID.
        item.creator_id = Some(resolved.to_string());
        item.creator_data = String::new();
    } else if item.creator_data.is_empty() {
        item.creator_id = Some(state.user.id.to_string());
    }

    item.owner = state.user.id;
    item.folder = load_folder.id;

    if item.asset_type == ASSET_TYPE_LINK {
        // The buffer holds the link's own text until the walk ends, so the
        // load's retention is the sum over its link members: `iar.members`
        // bounds the count and the member caps bound one body, and this is
        // the byte bound on the product. Charge what the item keeps, after
        // the OSPA rewrite has replaced the creator strings.
        let retained = u64::try_from(
            item.name.len()
                + item.description.len()
                + item.creator_id.as_deref().map_or(0, str::len)
                + item.creator_data.len(),
        )
        .unwrap_or(u64::MAX);
        let observed = state.link_bytes.saturating_add(retained);
        if observed > MAX_LINK_BYTES {
            return Err(refuse_load(IAR_LINK_BYTES, MAX_LINK_BYTES, observed));
        }
        state.link_bytes = observed;
        let link_folder = item.folder;
        state.inv_links.push(item);
        if !state.loaded_ids.contains(&link_folder)
            && !state.inv_links_folders.contains_key(&link_folder)
        {
            state
                .inv_links_folders
                .insert(link_folder, load_folder.clone());
        }
        return Ok(None);
    }

    // The pin records the creator beside the item's asset id here
    // (`m_creatorIdForAssetId`, 482) for the `_object.xml` rewrite to read
    // (534–549). Q682 stores no asset body and nothing reads that map, so
    // the port does not carry it; Q686 (P5.69, TB164) owns it and the
    // rewrite.
    if state.item_adds >= MAX_LOAD_ITEMS {
        return Err(refuse_load(
            IAR_LOAD_ITEMS,
            MAX_LOAD_ITEMS,
            state.item_adds + 1,
        ));
    }
    state.item_adds += 1;
    // The pin counts the item even when `AddItem` refuses it, warning instead.
    if !inventory.add_item(&item, notices) {
        notices.push(Notice::new(
            Level::Warning,
            format!(
                "[INVENTORY ARCHIVER]: Unable to save item {0} in folder {1}",
                item.name, item.folder
            ),
        ));
    }
    Ok(Some(item))
}

/// `LoadInventoryLinks`.
fn load_inventory_links(
    state: &mut State,
    inventory: &mut impl IarInventory,
    notices: &mut Vec<Notice>,
) -> Result<(), LoadError> {
    for link in std::mem::take(&mut state.inv_links) {
        let target = link.asset_id;
        let Some(new_id) = state.item_ids.get(&target).copied() else {
            // A link whose target never loaded is skipped without a word.
            continue;
        };
        let mut item = link;
        item.asset_id = new_id;
        if state.item_adds >= MAX_LOAD_ITEMS {
            return Err(refuse_load(
                IAR_LOAD_ITEMS,
                MAX_LOAD_ITEMS,
                state.item_adds + 1,
            ));
        }
        state.item_adds += 1;
        if inventory.add_item(&item, notices) {
            state.items_ok += 1;
            let folder = item.folder;
            if !state.loaded_ids.contains(&folder)
                && let Some(link_folder) = state.inv_links_folders.get(&folder)
            {
                state.push_loaded(LoadedNode {
                    id: link_folder.id,
                    kind: NodeKind::Folder,
                    name: link_folder.name.clone(),
                });
            }
        } else {
            notices.push(Notice::new(
                Level::Warning,
                format!(
                    "[INVENTORY ARCHIVER]: Unable to save item {0} in folder {1}",
                    item.name, item.folder
                ),
            ));
        }
    }
    state.item_ids.clear();
    state.inv_links.clear();
    state.inv_links_folders.clear();
    Ok(())
}

/// `LoadAssetFile`. The counters run exactly as the pin's do, including the
/// `successful % 50` line that fires on the first failure, and
/// `assets_loaded` is set even when the analysis failed.
fn load_asset_file(p: &str, notices: &mut Vec<Notice>, state: &mut State) -> Result<(), LoadError> {
    if !state.inventory_nodes_loaded {
        return Err(LoadError::new(format!(
            "The IAR you are trying to load does not list all {INVENTORY_PATH} before {ASSETS_PATH}.  Aborting load"
        )));
    }
    if analyze_asset(p, notices) {
        state.assets_ok += 1;
    } else {
        state.assets_failed += 1;
    }
    if state.assets_ok.is_multiple_of(50) {
        notices.push(Notice::new(
            Level::Debug,
            format!(
                "[INVENTORY ARCHIVER]: Loaded {0} assets...",
                state.assets_ok
            ),
        ));
    }
    state.assets_loaded = true;
    Ok(())
}

/// `LoadAsset` up to the store. The extension table decides the type; the pin
/// never maps an extension to `AssetType.Unknown`, so its unknown-type warning
/// is dead code and is not carried. The `AssetType.Object` creator rewrite is
/// Q686's; the analysis counts a passing asset as a restore because the pin's
/// `Store` returns nothing that can fail.
fn analyze_asset(p: &str, notices: &mut Vec<Notice>) -> bool {
    let filename = &p[ASSETS_PATH.len()..];
    let separator = match filename.rfind('_') {
        // `indx < 32` refuses a short uuid part, and no separator at all.
        Some(index) if index >= 32 => index,
        _ => {
            notices.push(Notice::new(
                Level::Error,
                format!(
                    "[INVENTORY ARCHIVER]: Could not find extension information in asset path {p} since it's missing the separator _.  Skipping"
                ),
            ));
            return false;
        }
    };
    let extension = &filename[separator..];
    if !known_asset_extension(extension) {
        notices.push(Notice::new(
            Level::Error,
            format!(
                "[INVENTORY ARCHIVER]: Tried to dearchive data with path {p} with an unknown type extension {extension}"
            ),
        ));
        return false;
    }
    items::uuid_parses(&filename[..separator])
}

/// `EXTENSION_TO_ASSET_TYPE`'s keys. The values decide the stored type, which
/// Q682 never stores; Q686 carries them with the rewrite.
fn known_asset_extension(extension: &str) -> bool {
    matches!(
        extension,
        "_animation.bvh"
            | "_bodypart.txt"
            | "_callingcard.txt"
            | "_clothing.txt"
            | "_folder.txt"
            | "_gesture.txt"
            | "_image.jpg"
            | "_image.tga"
            | "_landmark.txt"
            | "_bytecode.lso"
            | "_script.lsl"
            | "_mesh.llmesh"
            | "_notecard.txt"
            | "_object.xml"
            | "_simstate.bin"
            | "_sound.ogg"
            | "_sound.wav"
            | "_texture.jp2"
            | "_texture.tga"
            | "_material.xml"
            | "_settings.bin"
            | "_prmat.dat"
    )
}

fn refuse_load(id: &'static str, configured: u64, observed: u64) -> LoadError {
    refuse(id, Kind::Hard, configured, observed, "iar");
    LoadError::new(format!("iar limit {id}"))
}

#[cfg(test)]
mod tests {
    use super::super::testrig::limit_hits;
    use super::super::testrig::{CallRecord, LIMIT_TEST, RecordingInventory, TestAccounts};
    use super::*;
    use flate2::write::GzEncoder;
    use std::io::Write;

    fn hits(id: &str) -> u64 {
        limit_hits(id, "refuse")
    }

    fn drop_hits(id: &str) -> u64 {
        limit_hits(id, "drop")
    }

    fn octal_field(size: i32) -> String {
        format!("{size:011o}")
    }

    fn header(name: &str, size_field: &[u8], kind: u8) -> Vec<u8> {
        let mut block = vec![0u8; 512];
        let bytes = name.as_bytes();
        block[..bytes.len()].copy_from_slice(bytes);
        block[124..124 + size_field.len()].copy_from_slice(size_field);
        block[156] = kind;
        block
    }

    fn member(path: &str, data: &[u8]) -> Vec<u8> {
        let mut bytes = header(
            path,
            octal_field(i32::try_from(data.len()).unwrap()).as_bytes(),
            b'0',
        );
        bytes.extend(data);
        if !data.len().is_multiple_of(512) {
            bytes.extend(vec![0u8; 512 - (data.len() % 512)]);
        }
        bytes
    }

    fn dir_member(path: &str) -> Vec<u8> {
        header(path, octal_field(0).as_bytes(), b'5')
    }

    fn gzipped(body: &[u8]) -> Vec<u8> {
        let mut encoder = GzEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(body).unwrap();
        encoder.finish().unwrap()
    }

    fn control_member() -> Vec<u8> {
        member(
            "archive.xml",
            br#"<archive major_version="0" minor_version="3"/>"#,
        )
    }

    fn item_xml(owner: Uuid) -> String {
        format!(
            concat!(
                "<InventoryItem>",
                "<ID>33333333-4444-4555-8666-000000000001</ID>",
                "<Name>Thing</Name>",
                "<AssetID>44444444-4444-4444-8444-000000000001</AssetID>",
                "<AssetType>1</AssetType><InvType>1</InvType>",
                "<CreatorUUID>{owner}</CreatorUUID>",
                "</InventoryItem>"
            ),
            owner = owner
        )
    }

    fn test_user() -> IarUser {
        IarUser {
            id: Uuid::new_v4(),
            first: "Percy".to_string(),
            last: "Shelley".to_string(),
        }
    }

    fn root_of(user: &IarUser) -> IarFolder {
        IarFolder {
            id: user.id,
            name: "My Inventory".to_string(),
            owner: user.id,
            folder_type: -1,
            parent: Uuid::nil(),
            version: 1,
        }
    }

    /// A long-name carrier declaring past the path cap: the walk's own
    /// session, wired by `iar_caps`, refuses it before the body, under the id
    /// the LIMITS row names. A swap to the OAR caps would report
    /// `oar.path-bytes` instead and this test goes red.
    #[test]
    fn the_walk_reports_the_path_cap_under_the_iar_id() {
        let _guard = LIMIT_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let field = octal_field(i32::try_from(iar_caps().path_bytes).unwrap() + 1);
        let block = header("././@LongLink", field.as_bytes(), b'L');
        let archive = gzipped(&block);
        let user = test_user();
        let mut state = State::new(false, user.clone());
        let mut inventory = RecordingInventory::new(&[root_of(&user)], Vec::new());
        let mut accounts = TestAccounts::new(Vec::new(), Vec::new());
        let mut notices = Vec::new();
        let before = hits(ferroan_diag::IAR_PATH_BYTES);
        let error = execute(
            &archive,
            "",
            &mut state,
            &mut inventory,
            &mut accounts,
            &mut notices,
        )
        .unwrap_err();
        assert!(
            error.message.contains(ferroan_diag::IAR_PATH_BYTES),
            "{}",
            error.message
        );
        assert_eq!(hits(ferroan_diag::IAR_PATH_BYTES), before + 1);
    }

    /// The folder placement cap: the counter at the ceiling, the walk's first
    /// folder refuses under `iar.load-folders` before any `AddFolder` runs,
    /// and the refusal reports through the diagnostics helper.
    #[test]
    fn the_folder_cap_refuses_before_placing() {
        let _guard = LIMIT_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let user = test_user();
        let mut state = State::new(false, user.clone());
        state.folder_adds = MAX_LOAD_FOLDERS;
        let mut inventory = RecordingInventory::new(&[root_of(&user)], Vec::new());
        let mut accounts = TestAccounts::new(Vec::new(), Vec::new());
        let mut notices = Vec::new();
        let mut body = control_member();
        body.extend(dir_member(
            "inventory/Loot__55555555-6666-4777-8888-000000000001",
        ));
        let before = hits(IAR_LOAD_FOLDERS);
        let error = execute(
            &gzipped(&body),
            "",
            &mut state,
            &mut inventory,
            &mut accounts,
            &mut notices,
        )
        .unwrap_err();
        assert!(
            error.message.contains(IAR_LOAD_FOLDERS),
            "{}",
            error.message
        );
        assert_eq!(hits(IAR_LOAD_FOLDERS), before + 1);
        assert!(inventory.calls.is_empty(), "the refusal placed a folder");
    }

    /// The item placement cap: the counter at the ceiling, the walk's first
    /// item refuses under `iar.load-items` before any `AddItem` runs.
    #[test]
    fn the_item_cap_refuses_before_placing() {
        let _guard = LIMIT_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let user = test_user();
        let mut state = State::new(false, user.clone());
        state.item_adds = MAX_LOAD_ITEMS;
        let mut inventory = RecordingInventory::new(&[root_of(&user)], Vec::new());
        let mut accounts = TestAccounts::new(Vec::new(), Vec::new());
        let mut notices = Vec::new();
        let mut body = control_member();
        body.extend(member(
            "inventory/Thing__33333333-4444-4555-8666-000000000001.xml",
            item_xml(user.id).as_bytes(),
        ));
        let before = hits(IAR_LOAD_ITEMS);
        let error = execute(
            &gzipped(&body),
            "",
            &mut state,
            &mut inventory,
            &mut accounts,
            &mut notices,
        )
        .unwrap_err();
        assert!(error.message.contains(IAR_LOAD_ITEMS), "{}", error.message);
        assert_eq!(hits(IAR_LOAD_ITEMS), before + 1);
        assert!(inventory.calls.is_empty(), "the refusal placed an item");
    }

    /// The per-class caps at their boundaries: a negative size is left for
    /// the read, which reports the pin's count text; a declaration exactly at
    /// the cap passes; one past it is refused under the id its row names.
    /// `assets/` and any other path carry no class cap, so the generic
    /// member cap stays their only bound.
    #[test]
    fn the_class_caps_refuse_past_their_cap_and_leave_the_rest() {
        let _guard = LIMIT_TEST.lock().unwrap_or_else(|e| e.into_inner());
        assert!(class_limit("archive.xml", -1).is_ok());
        assert!(class_limit("inventory/a.xml", -1).is_ok());
        let control_cap = i32::try_from(MAX_CONTROL_BYTES).unwrap();
        let item_cap = i32::try_from(MAX_ITEM_BYTES).unwrap();
        assert!(class_limit("archive.xml", control_cap).is_ok());
        assert!(class_limit("inventory/a.xml", item_cap).is_ok());
        for (path, cap, id) in [
            ("archive.xml", control_cap, ferroan_diag::IAR_CONTROL_BYTES),
            ("inventory/a.xml", item_cap, ferroan_diag::IAR_ITEM_BYTES),
        ] {
            let before = hits(id);
            let error = class_limit(path, cap + 1).unwrap_err();
            assert!(error.message.contains(id), "{path}: {}", error.message);
            assert_eq!(hits(id), before + 1, "{path}");
        }
        assert!(class_limit("assets/a_image.jpg", i32::MAX).is_ok());
        assert!(class_limit("userprofiles/x", i32::MAX).is_ok());
    }

    /// The caps run inside the walk, before the body: a control member
    /// declaring past `iar.control-bytes` and an `inventory/` member
    /// declaring past `iar.item-bytes` each refuse the load under their own
    /// id, with no body behind the declaration for the read to reach. A walk
    /// that dropped the check would fail these on the short read's text
    /// instead, or parse nothing and move on.
    #[test]
    fn the_walk_refuses_an_oversized_member_before_reading_it() {
        let _guard = LIMIT_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let user = test_user();
        let control_cap = i32::try_from(MAX_CONTROL_BYTES).unwrap();
        let item_cap = i32::try_from(MAX_ITEM_BYTES).unwrap();
        let cases = [
            (
                "archive.xml",
                control_cap + 1,
                ferroan_diag::IAR_CONTROL_BYTES,
            ),
            (
                "inventory/Thing__33333333-4444-4555-8666-000000000001.xml",
                item_cap + 1,
                ferroan_diag::IAR_ITEM_BYTES,
            ),
        ];
        for (path, declared, id) in cases {
            let mut state = State::new(false, user.clone());
            let mut inventory = RecordingInventory::new(&[root_of(&user)], Vec::new());
            let mut accounts = TestAccounts::new(Vec::new(), Vec::new());
            let mut notices = Vec::new();
            let block = header(path, octal_field(declared).as_bytes(), b'0');
            let archive = gzipped(&block);
            let before = hits(id);
            let error = execute(
                &archive,
                "",
                &mut state,
                &mut inventory,
                &mut accounts,
                &mut notices,
            )
            .unwrap_err();
            assert!(error.message.contains(id), "{path}: {}", error.message);
            assert_eq!(hits(id), before + 1, "{path}");
            assert!(
                inventory.calls.is_empty(),
                "{path}: the refusal placed something"
            );
        }
    }

    /// The link charge runs inside the walk: a load whose link text would
    /// carry the retained buffer past `iar.link-bytes` refuses under that id
    /// and reports once, before anything is placed. The counter starts eight
    /// bytes under the cap so the refusal proves the sum, not the preset:
    /// the link's own 41 bytes of text cross it.
    #[test]
    fn the_link_cap_refuses_when_retention_would_pass_it() {
        let _guard = LIMIT_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let user = test_user();
        let mut state = State::new(false, user.clone());
        state.link_bytes = MAX_LINK_BYTES - 8;
        let mut inventory = RecordingInventory::new(&[root_of(&user)], Vec::new());
        let mut accounts = TestAccounts::new(Vec::new(), Vec::new());
        let mut notices = Vec::new();
        let name = "x".repeat(32);
        let xml = format!(
            concat!(
                "<InventoryItem>",
                "<ID>33333333-4444-4555-8666-000000000001</ID>",
                "<Name>{name}</Name>",
                "<AssetID>44444444-4444-4444-8444-000000000001</AssetID>",
                "<AssetType>24</AssetType>",
                "<CreatorUUID>ospa-none</CreatorUUID>",
                "</InventoryItem>"
            ),
            name = name
        );
        let mut body = control_member();
        body.extend(member(
            "inventory/LinkThing__33333333-4444-4555-8666-000000000001.xml",
            xml.as_bytes(),
        ));
        let before = hits(IAR_LINK_BYTES);
        let error = execute(
            &gzipped(&body),
            "",
            &mut state,
            &mut inventory,
            &mut accounts,
            &mut notices,
        )
        .unwrap_err();
        assert!(error.message.contains(IAR_LINK_BYTES), "{}", error.message);
        assert_eq!(hits(IAR_LINK_BYTES), before + 1);
        assert!(inventory.calls.is_empty(), "the refusal placed something");
    }

    /// The charge is the link's own retained text, summed over the walk, and
    /// nothing else feeds it: item A keeps its name, creator and creator-data
    /// as written (the OSPA does not resolve and the data is not empty, so
    /// the rewrite leaves both), and item B keeps name and description plus
    /// the user-id string its empty creator-data replaces the creator with.
    /// The expected sum is derived from the literals the test writes, not
    /// from the state, so a charge that missed a field, charged the member
    /// body instead, or never ran goes red here.
    #[test]
    fn the_link_charge_sums_the_deferred_items_text() {
        let _guard = LIMIT_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let user = test_user();
        let mut state = State::new(false, user.clone());
        let mut inventory = RecordingInventory::new(&[root_of(&user)], Vec::new());
        let mut accounts = TestAccounts::new(Vec::new(), Vec::new());
        let mut notices = Vec::new();
        let alpha = concat!(
            "<InventoryItem>",
            "<ID>33333333-4444-4555-8666-0000000000a1</ID>",
            "<Name>AlphaLink</Name>",
            "<AssetID>44444444-4444-4444-8444-0000000000a1</AssetID>",
            "<AssetType>24</AssetType>",
            "<CreatorUUID>ospa-none</CreatorUUID>",
            "<CreatorData>data-1</CreatorData>",
            "</InventoryItem>"
        );
        let beta = concat!(
            "<InventoryItem>",
            "<ID>33333333-4444-4555-8666-0000000000b1</ID>",
            "<Name>BetaLink</Name>",
            "<AssetID>44444444-4444-4444-8444-0000000000b1</AssetID>",
            "<AssetType>24</AssetType>",
            "<Description>second link</Description>",
            "<CreatorUUID>55555555-6666-4777-8888-000000000002</CreatorUUID>",
            "</InventoryItem>"
        );
        let mut body = control_member();
        body.extend(member(
            "inventory/AlphaLink__33333333-4444-4555-8666-0000000000a1.xml",
            alpha.as_bytes(),
        ));
        body.extend(member(
            "inventory/BetaLink__33333333-4444-4555-8666-0000000000b1.xml",
            beta.as_bytes(),
        ));
        let outcome = execute(
            &gzipped(&body),
            "",
            &mut state,
            &mut inventory,
            &mut accounts,
            &mut notices,
        )
        .expect("the link charge refused the load");
        // Both targets never loaded, so `LoadInventoryLinks` skips both and
        // the walk completes with no placement.
        assert!(
            matches!(outcome, ExecuteOutcome::Completed(0)),
            "{outcome:?}"
        );
        // A: name 9 + description 0 + creator 9 ("ospa-none") + data 5.
        // B: name 8 + description 12 + creator 36 (the user id the empty
        // data replaced it with) + data 0. The zero-length fields stay in
        // this comment and drop out of the sum below.
        let expected = (9 + 9 + 5) + (8 + 12 + user.id.to_string().len());
        assert_eq!(state.link_bytes, expected as u64);
    }

    /// The OSPA notice ceiling through the walk, on two items: an archive whose
    /// items each carry a creator string of 4,096 components loads, places both
    /// and resolves both creators, and the warnings the load retains together
    /// stay under the ceiling. Neither placement cap can bound this — each item
    /// is one of the 65,536 they allow and each member one of the 262,144
    /// `iar.members` allows — so the ceiling is the only thing between such an
    /// archive and the square of its component count. Two items are what makes
    /// the ceiling one load's and not one item's: each on its own retains under
    /// the ceiling, and a budget charged per item would retain both. The
    /// resolution still reaches the `n` tuple past the components the ceiling
    /// dropped, which is what keeps the placed creator the pin's.
    #[test]
    fn the_ospa_ceiling_keeps_the_load_and_bounds_its_notices() {
        let _guard = LIMIT_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let user = test_user();
        let found = Uuid::parse_str("eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee").unwrap();
        let mut state = State::new(false, user.clone());
        let mut inventory = RecordingInventory::new(&[root_of(&user)], Vec::new());
        let mut accounts = TestAccounts::new(
            vec![IarUser {
                id: found,
                first: "First".to_owned(),
                last: "Last".to_owned(),
            }],
            Vec::new(),
        );
        let mut notices = Vec::new();
        let creator = format!("ospa:{}|n=First Last", "x|".repeat(4_095));
        let items = [("Thing", 1u32), ("Thing2", 2)];
        let mut body = control_member();
        for (name, slot) in items {
            let xml = format!(
                concat!(
                    "<InventoryItem>",
                    "<ID>33333333-4444-4555-8666-00000000000{slot}</ID>",
                    "<Name>{name}</Name>",
                    "<AssetID>44444444-4444-4444-8444-00000000000{slot}</AssetID>",
                    "<AssetType>1</AssetType><InvType>1</InvType>",
                    "<CreatorUUID>{creator}</CreatorUUID>",
                    "</InventoryItem>"
                ),
                slot = slot,
                name = name,
                creator = creator
            );
            let path = format!(
                "inventory/{name}__33333333-4444-4555-8666-00000000000{slot}.xml",
                name = name,
                slot = slot
            );
            body.extend(member(&path, xml.as_bytes()));
        }
        let before = drop_hits(ferroan_diag::IAR_OSPA_NOTICE_BYTES);
        let outcome = execute(
            &gzipped(&body),
            "",
            &mut state,
            &mut inventory,
            &mut accounts,
            &mut notices,
        )
        .expect("the notice ceiling refused the load");
        assert!(
            matches!(outcome, ExecuteOutcome::Completed(2)),
            "{outcome:?}"
        );
        // The square the ceiling refuses: every component with no `=` of every
        // item retains a warning carrying that item's whole string.
        let meat = creator
            .strip_prefix("ospa:")
            .expect("the creator carries the OSPA prefix");
        let logged = meat.split('|').filter(|tuple| !tuple.contains('=')).count();
        let unbounded = u64::try_from(logged * creator.len() * items.len()).unwrap_or(u64::MAX);
        assert!(
            unbounded > 16 * ospa::MAX_OSPA_NOTICE_BYTES,
            "the case no longer reaches the square: {unbounded}"
        );
        let retained: usize = notices.iter().map(|notice| notice.message.len()).sum();
        let cap = ospa::MAX_OSPA_NOTICE_BYTES as usize;
        assert!(
            retained <= cap,
            "the load retained {retained} of the {unbounded} bytes two items would carry"
        );
        assert!(
            notices.iter().any(|notice| notice
                .message
                .starts_with("[OSP RESOLVER]: Ignoring non-tuple component ")),
            "the walk logged no OSPA warning at all"
        );
        assert_eq!(
            drop_hits(ferroan_diag::IAR_OSPA_NOTICE_BYTES),
            before + 1,
            "the ceiling did not report once"
        );
        // Both items are placed, and each creator is the account the `n` tuple
        // names, past the components the ceiling dropped.
        let expected = found.to_string();
        let placed: Vec<&str> = inventory
            .calls
            .iter()
            .filter_map(|call| match call {
                CallRecord::Item(item) => item.creator_id.as_deref(),
                CallRecord::Folder(_) => None,
            })
            .collect();
        assert_eq!(placed.len(), items.len(), "an item was not placed");
        for creator in &placed {
            assert_eq!(
                *creator, expected,
                "a placed creator is not the account the `n` tuple names"
            );
        }
    }
}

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
//   Source/OpenSim.Region.CoreModules/Avatar/Inventory/Archiver/InventoryArchiverModule.cs
//     (HandleLoadInvConsoleCommand 390-427, DearchiveInventory 341-388 and
//      293-339, GetUserInfo 554-587, LoadInvConsoleCommandCompleted 523-545,
//      DEFAULT_INV_BACKUP_FILENAME 59)
//   Source/OpenSim.Region.CoreModules/Avatar/Inventory/Archiver/InventoryArchiveReadRequest.cs
//     (the load; see `load`)
//   Source/OpenSim.Region.CoreModules/Avatar/Inventory/Archiver/InventoryArchiveUtils.cs
//     (the path operations; see `path`)
//   Source/OpenSim.Framework.Serialization/ArchiveConstants.cs
//     (the archive path constants and ExtractPlainPathFromIarPath)
//   Source/OpenSim.Framework.Serialization/External/OspResolver.cs (ResolveOspa)
//   Source/OpenSim.Framework.Serialization/External/UserInventoryItemSerializer.cs
//     (the item deserializer; see `items`)
//   Source/OpenSim.Framework.Serialization/External/ExternalRepresentationUtils.cs
//     (ExecuteReadProcessors; see `items`)
//   Source/OpenSim.Framework/Util.cs (ReadUUID, ReadBoolean, Md5Hash)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! `load iar`: the inventory archive load of Q682 (row P5.67).
//!
//! [`parse_load_iar`] reads the console line as the handler does, and
//! [`load_iar_command`] runs the whole command: the user lookup and password
//! check, the archive walk ([`load`]), and the loaded event's log lines.
//! [`load_iar`] runs the walk alone, as `InventoryArchiveReadRequest` does
//! without a module, and [`open_load_path`] resolves the command's load path
//! as `ArchiveHelpers.GetStream` does: a local file and an `http`/`https`
//! fetch each under their own byte cap — `iar.local-file-bytes` and
//! `iar.fetch-bytes` — and the bare-path shapes through the .NET `Uri` rules
//! the recorded sources pin. The inventory service and the
//! account and authentication services arrive as [`IarInventory`] and
//! [`IarAccounts`]; the report carries [`IarReport::loaded_nodes`] for the
//! viewer push.
//!
//! Q683's client update rides those nodes: [`folder_packets`] and
//! [`item_event`] are the payloads `UpdateClientWithLoadedNodes` sends a
//! logged-in owner — the folder walk's bulk-update packets and the item
//! event the caps queue — byte-replayed against the Pin10 recordings, and
//! the region's `iar_drive` gates the push on the owner's seat and reads
//! the nodes back through the inventory service. The console command's
//! wiring is the later row.
//!
//! [`save_iar_command`] and [`save_iar`] are the other half of the module, the
//! `save iar` write of Q684 (row P5.68). That row owns the folder walk, the
//! item member and its XML, the control file and the `userprofiles/` member
//! the pin leaves commented out; P5.68a (Q685) owns the filters and the
//! `assets/` members, and `save.rs` names which option each side reads.
//!
//! Q682 places folders and items and stores no asset body: the `assets/`
//! members run through the order checks and the path analysis, and the
//! object-asset creator rewrite is Q686. The tar bounds are the `iar.*` rows
//! of `docs/LIMITS.md`, reported through ferroan-diag; the two placement caps
//! refuse the load past 65,536 `AddFolder`/`AddItem` attempts and keep the
//! placements made before the refusal, as a mid-load throw does. The
//! per-class caps refuse an `archive.xml` past 8 MiB and an `inventory/`
//! member past 1 MiB before their bodies are read, and `iar.link-bytes`
//! bounds what the deferred-link buffer retains across the walk. The creator
//! resolver's warnings carry text from the archive member, so
//! `iar.ospa-notice-bytes` bounds what one load keeps of them and drops the
//! rest without changing the resolution or the placement.

mod console;
mod items;
mod load;
mod ospa;
mod path;
mod push;
mod save;
mod save_console;
mod source;

#[cfg(test)]
mod replay;
#[cfg(test)]
mod save_crosscheck;
#[cfg(test)]
mod save_replay;
#[cfg(test)]
mod testrig;

pub use console::{DEFAULT_LOAD_PATH, LoadIarCommand, LoadIarParse, USAGE, parse_load_iar};
pub use push::{
    FolderContents, IarFolderContents, PushFolder, PushItem, folder_packets, item_event,
};
pub use save::{
    IarSaveError, IarSaveFailure, IarSaveReport, IarSavedMember, MemberKind, SaveOutcome, save_iar,
    save_iar_command, save_iar_to_file,
};
pub use save_console::{
    DEFAULT_SAVE_PATH, HOME_WARNING, IarSaveOptions, SAVE_IAR_USAGE, SaveIarCommand, SaveIarParse,
    parse_save_iar,
};
pub use source::{
    FetchError, FetchReply, IarFetch, MAX_FETCH_BYTES, MAX_LOCAL_FILE_BYTES, SourceError,
    open_load_path,
};

use md5::{Digest, Md5};
use uuid::Uuid;

use ferroan_diag::{IAR_MEMBER_BYTES, IAR_MEMBERS, IAR_PATH_BYTES};

/// `ArchiveConstants.CONTROL_FILE_PATH`.
pub(super) const CONTROL_FILE_PATH: &str = "archive.xml";
/// `ArchiveConstants.ASSETS_PATH`.
pub(super) const ASSETS_PATH: &str = "assets/";
/// `ArchiveConstants.INVENTORY_PATH`.
pub(super) const INVENTORY_PATH: &str = "inventory/";

/// `FolderType.None`.
pub(super) const FOLDER_TYPE_NONE: i16 = -1;
/// `FolderType.Outfit`.
pub(super) const FOLDER_TYPE_OUTFIT: i16 = 47;
/// `FolderType.MyOutfits`.
pub(super) const FOLDER_TYPE_MY_OUTFITS: i16 = 48;
/// `AssetType.Link`, the item type `LoadItem` defers.
pub(super) const ASSET_TYPE_LINK: i32 = 24;
/// `AssetType.Object`, the one asset type `LoadAsset` rewrites before it
/// stores (`InventoryArchiveReadRequest.cs` 531). `EXTENSION_TO_ASSET_TYPE`
/// spells it an `sbyte`, and `AssetBase.Type` carries it, so the stored type
/// is an `i8` here and not the item type's `i32`.
pub(super) const ASSET_TYPE_OBJECT: i8 = 6;
/// The `_object.xml` extension, the one key of `EXTENSION_TO_ASSET_TYPE` whose
/// value is `AssetType.Object` and the only member whose body the load parses.
pub(super) const OBJECT_EXTENSION: &str = "_object.xml";

/// The tar reader's bounds, the same values as the OAR walk under the `iar`
/// ids. One row each in `docs/LIMITS.md`.
const MAX_TAR_MEMBERS: u64 = 262_144;
const MAX_TAR_MEMBER_BYTES: u64 = 1_610_612_736;
const MAX_TAR_PATH_BYTES: u64 = 1024;

/// The placement caps: `AddFolder` and `AddItem` attempts in one load. One row
/// each in `docs/LIMITS.md`.
pub(super) const MAX_LOAD_FOLDERS: u64 = 65_536;
pub(super) const MAX_LOAD_ITEMS: u64 = 65_536;

/// The IAR per-class caps, refused before the body is read: the control file
/// carries the same cap as `oar.control-bytes`, and an `inventory/` member a
/// MiB. A pin's item XML is a few hundred bytes and its control file is one
/// small document, so neither loses a real archive, and the generic
/// `iar.member-bytes` is far above what either body needs to be read whole,
/// decoded and parsed. One row each in `docs/LIMITS.md`.
pub(super) const MAX_CONTROL_BYTES: u64 = 8 * 1024 * 1024;
pub(super) const MAX_ITEM_BYTES: u64 = 1024 * 1024;

/// One `_object.xml` asset member's body: the member the load decodes, parses
/// into a scene-object tree, rewrites and keeps, so it carries the same class
/// cap the OAR walk puts on an `objects/` member. One row in
/// `docs/LIMITS.md`.
pub(super) const MAX_OBJECT_BYTES: u64 = 64 * 1024 * 1024;

/// The route the shared object-asset reader reports the IAR load's refusals
/// under. One feature reports one route: the OAR load's object assets report
/// `oar.xml-depth` under `oar`, and this load's `_object.xml` members report
/// `iar.xml-depth` under `iar` through the same reader.
pub(crate) const IAR_XML_ROUTE: crate::oar::assets::XmlRoute = crate::oar::assets::XmlRoute {
    depth_id: ferroan_diag::IAR_XML_DEPTH,
    route: "iar",
};

/// The deferred-link buffer's retained-bytes cap for one load: the text the
/// walk keeps of its link members until `LoadInventoryLinks` runs. The
/// member caps bound one link and `iar.members` bounds their count, so this
/// is what bounds the product a small gzip archive can retain. One row in
/// `docs/LIMITS.md`.
pub(super) const MAX_LINK_BYTES: u64 = 64 * 1024 * 1024;

/// One log line the load emits, at the level the pin's logger call names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Error,
    Warning,
    Information,
    Debug,
}

impl Level {
    /// The `Microsoft.Extensions.Logging` level name the fixture records.
    pub fn as_str(&self) -> &'static str {
        match self {
            Level::Error => "Error",
            Level::Warning => "Warning",
            Level::Information => "Information",
            Level::Debug => "Debug",
        }
    }
}

/// One log line, level and formatted message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub level: Level,
    pub message: String,
}

impl Notice {
    pub(super) fn new(level: Level, message: impl Into<String>) -> Notice {
        Notice {
            level,
            message: message.into(),
        }
    }
    pub(super) fn error(message: impl Into<String>) -> Notice {
        Notice::new(Level::Error, message)
    }
    pub(super) fn warning(message: impl Into<String>) -> Notice {
        Notice::new(Level::Warning, message)
    }
    pub(super) fn information(message: impl Into<String>) -> Notice {
        Notice::new(Level::Information, message)
    }
    pub(super) fn debug(message: impl Into<String>) -> Notice {
        Notice::new(Level::Debug, message)
    }
}

/// `InventoryFolderBase` as the load creates and the service stores it: the
/// columns `XInventoryService` round-trips, with the name the setters keep.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IarFolder {
    pub id: Uuid,
    pub name: String,
    pub owner: Uuid,
    /// `FolderType` as the `short` column stores it.
    pub folder_type: i16,
    pub parent: Uuid,
    pub version: u16,
}

/// `InventoryItemBase` as the deserializer fills it and `LoadItem` rewrites
/// it: the columns `XInventoryService` round-trips. `creator_id` is the C#
/// string, which starts null and only the processors and `LoadItem` fill.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IarItem {
    pub id: Uuid,
    pub folder: Uuid,
    pub owner: Uuid,
    pub name: String,
    pub description: String,
    pub inv_type: i32,
    pub asset_id: Uuid,
    pub asset_type: i32,
    pub sale_type: u8,
    pub sale_price: i32,
    pub base_permissions: u32,
    pub current_permissions: u32,
    pub everyone_permissions: u32,
    pub next_permissions: u32,
    /// No processor writes it; the column round-trips the zero.
    pub group_permissions: u32,
    pub group_id: Uuid,
    pub group_owned: bool,
    pub flags: u32,
    pub creation_date: i32,
    /// No processor writes it; the column round-trips the zero id.
    pub experience_id: Uuid,
    /// The C# `CreatorId` string: null until a processor or `LoadItem` fills it.
    pub creator_id: Option<String>,
    pub creator_data: String,
}

impl IarItem {
    /// `new InventoryItemBase()`: the field initializers, with the creation
    /// date the clock supplies.
    pub(super) fn blank(now: u32) -> IarItem {
        IarItem {
            id: Uuid::nil(),
            folder: Uuid::nil(),
            owner: Uuid::nil(),
            name: String::new(),
            description: String::new(),
            inv_type: 0,
            asset_id: Uuid::nil(),
            asset_type: 0,
            sale_type: 0,
            sale_price: 0,
            base_permissions: 0,
            current_permissions: 0,
            everyone_permissions: 0,
            next_permissions: 0,
            group_permissions: 0,
            group_id: Uuid::nil(),
            group_owned: false,
            flags: 0,
            creation_date: i32::try_from(now).unwrap_or(i32::MAX),
            experience_id: Uuid::nil(),
            creator_id: None,
            creator_data: String::new(),
        }
    }
}

/// The `UserAccount` the load resolves: its id is the owner and creator of
/// everything the load places.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IarUser {
    pub id: Uuid,
    pub first: String,
    pub last: String,
}

/// The inventory service the load writes through, as `IInventoryService`
/// answers the request. The implementer runs the pin's checks and logs its
/// `[XINVENTORY]` warnings into the shared notice list.
pub trait IarInventory {
    /// `GetRootFolder`: the first folder named "My Inventory" among the
    /// user's parentless folders, else the first of them.
    fn get_root_folder(&mut self, user: Uuid) -> Option<IarFolder>;
    /// `GetFolderContent`: the folder's child folders and items, each in storage
    /// order. The load reads no items through it; the save walk does.
    fn get_folder_content(&mut self, owner: Uuid, folder: Uuid) -> IarContent;
    /// `AddFolder`: false when the id exists or a second system folder of the
    /// type would sit under the root, with the pin's warnings.
    fn add_folder(&mut self, folder: &IarFolder, notices: &mut Vec<Notice>) -> bool;
    /// `AddItem`: what `StoreItem` answers.
    fn add_item(&mut self, item: &IarItem, notices: &mut Vec<Notice>) -> bool;
}

/// One folder's contents as the save walk reads them: `InventoryCollection`'s
/// two lists, the folders in storage order and then the items in storage order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IarContent {
    pub folders: Vec<IarFolder>,
    pub items: Vec<IarItem>,
}

/// The inventory service the save reads through, as `IInventoryService` answers
/// the write request. It is the load's service plus the two calls only the save
/// makes, so the path analysis runs over either unchanged and the walk reads one
/// folder's contents once.
pub trait IarSaveInventory: IarInventory {
    /// `GetFolderItems`: the folder's items in storage order, the call
    /// `FindItemsByPath` makes at one path component.
    fn get_folder_items(&mut self, owner: Uuid, folder: Uuid) -> Vec<IarItem>;
    /// `IUserAccountService.GetUserAccount(UUID.Zero, id)`, which both
    /// `OspResolver.MakeOspa` and the `--home` creator tail call. `None` is the
    /// pin's null account, and the pin's two callers answer it differently.
    fn get_account(&mut self, id: Uuid) -> Option<IarUser>;
}

/// The account and authentication services the command's user lookup runs
/// through. The pin passes a scope to both `GetUserAccount` calls (the region
/// scope for the command's user, `UUID.Zero` for the OSPA name); Ferroan keeps
/// one grid's accounts, so the scope is not modelled.
pub trait IarAccounts {
    /// `GetUserAccount(scope, firstName, lastName)`.
    fn get_user_by_name(&mut self, first: &str, last: &str) -> Option<IarUser>;
    /// `Authenticate(id, encpass, 1)`: the token on success, the empty string
    /// on a wrong password, and `Err` where the pin's call throws.
    fn authenticate(&mut self, id: Uuid, encpass: &str) -> Result<String, String>;
}

/// One asset `LoadAsset` hands `IAssetService.Store` (`InventoryArchiveReadRequest.cs`
/// 558–564). The pin builds `new AssetBase(assetId, "From IAR", assetType,
/// UUID.Zero.ToString())` and sets `Data`; the fourth constructor argument is
/// the **creator id**, not a local id and not the owner, and `AssetBase.cs`
/// 106–124 keeps it as `AssetMetadata.CreatorID`. Only an `AssetType.Object`
/// member reaches the store rewritten, and only that type is stored by this
/// row: the pin stores the other twenty-one known extensions' bodies
/// unchanged, and a row that owns them is not this one's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IarStoredAsset {
    /// `asset.FullID`, the id parsed out of the member's path.
    pub id: Uuid,
    /// `"From IAR"`, the constructor's second argument.
    pub name: String,
    /// `asset.Type`, the `sbyte` `EXTENSION_TO_ASSET_TYPE` maps the extension to.
    pub type_code: i8,
    /// `asset.CreatorID`, the constructor's fourth argument: the zero id's
    /// spelling, for every asset this load stores.
    pub creator_id: String,
    /// `asset.Data`: the rewritten object XML plus the trailing NUL
    /// `Utils.StringToBytes` appends, for an object; the member's own bytes
    /// for every other type this row stores.
    pub data: Vec<u8>,
}

/// The asset service the load stores through, as `IAssetService` answers
/// `Store`. Synchronous, as [`IarInventory`] is: the pin's `Store` returns the
/// asset's id and nothing the load reads, and the region's asset client is
/// async, so a wiring row awaits it outside this call. The implementer keeps
/// what it stores; the load neither inspects the answer nor fails on it, as
/// the pin's does not.
pub trait IarAssetStore {
    /// `Store(asset)`.
    fn store(&mut self, asset: &IarStoredAsset);
}

/// One entry of `Execute`'s `m_loadedNodes` dictionary, in insertion order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadedNode {
    pub id: Uuid,
    pub kind: NodeKind,
    pub name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeKind {
    Folder,
    Item,
}

/// The `OnInventoryArchiveLoaded` event the console-level module fires.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IarOutcome {
    pub succeeded: bool,
    /// `m_successfulItemRestores`, or 0 on the failed event.
    pub load_count: i32,
    /// The caught exception's message.
    pub exception: Option<String>,
}

/// What one run produced: the ordered notices, the event, the loaded nodes,
/// the `OptionException` text when the line did not parse, and the
/// [`SourceError`] when the load path resolution refused before the walk.
#[derive(Clone, Debug, Default)]
pub struct IarReport {
    pub notices: Vec<Notice>,
    /// `None` when no event can fire: the line did not start the load, the
    /// user was not found, the inventory path resolved to nothing, the load
    /// path resolution refused, or the request-level [`load_iar`] ran without
    /// a module.
    pub outcome: Option<IarOutcome>,
    pub loaded_nodes: Vec<LoadedNode>,
    pub option_exception: Option<String>,
    /// The pin lets the load path's exception leave the handler — only
    /// `InventoryArchiverException` is caught — so [`load_iar_command_source`]
    /// surfaces it here, after the lines already logged, with no event and no
    /// placement.
    pub source_error: Option<SourceError>,
}

/// A failure the walk throws. The message is the pin's exception text where
/// the text is fixed; a pull-parser position (a malformed document's line and
/// column) is not reproducible from the tree parse, and those failures carry
/// Ferroan's own text with the fixture marking the case.
#[derive(Clone, Debug)]
pub(super) struct LoadError {
    pub message: String,
}

impl LoadError {
    pub(super) fn new(message: impl Into<String>) -> LoadError {
        LoadError {
            message: message.into(),
        }
    }
    /// A failure whose pin message carries a line and a position.
    pub(super) fn document(message: impl Into<String>) -> LoadError {
        LoadError::new(message)
    }
}

/// `Encoding.ASCII.GetString`: every byte at or above 0x80 reads as `?`.
pub(super) fn ascii_decode(data: &[u8]) -> Vec<u8> {
    data.iter()
        .map(|&byte| if byte < 0x80 { byte } else { b'?' })
        .collect()
}

/// The wall clock in Unix seconds, as the item default takes it.
pub(super) fn unix_now() -> u32 {
    u32::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_secs())
            .unwrap_or(0),
    )
    .unwrap_or(u32::MAX)
}

/// `Util.Md5Hash`: the lowercase hex of MD5 over the UTF-8 bytes.
pub(super) fn md5_hex(text: &str) -> String {
    format!("{:x}", Md5::digest(text.as_bytes()))
}

/// The tar reader's bounds for this walk, under the `iar` ids.
pub(super) fn iar_caps() -> crate::oar::tar::Caps {
    crate::oar::tar::Caps {
        members: MAX_TAR_MEMBERS,
        members_id: IAR_MEMBERS,
        member_bytes: MAX_TAR_MEMBER_BYTES,
        member_bytes_id: IAR_MEMBER_BYTES,
        path_bytes: MAX_TAR_PATH_BYTES,
        path_bytes_id: IAR_PATH_BYTES,
        route: "iar",
    }
}

/// `InventoryArchiveReadRequest.Execute` without a module: the walk runs, no
/// event fires, and a failure is visible only through the notices and the
/// partial [`IarReport::loaded_nodes`], as the pin's request-level caller sees
/// it.
pub fn load_iar(
    bytes: &[u8],
    merge: bool,
    user: &IarUser,
    inv_path: &str,
    inventory: &mut impl IarInventory,
    accounts: &mut impl IarAccounts,
    assets: &mut impl IarAssetStore,
) -> IarReport {
    let mut notices = Vec::new();
    let mut state = load::State::new(merge, user.clone());
    // The request-level caller cannot observe the exception: the pin catches
    // it inside `Execute` and reports it only through the module's event.
    let _ = load::execute(
        bytes,
        inv_path,
        &mut state,
        inventory,
        accounts,
        assets,
        &mut notices,
    );
    IarReport {
        notices,
        outcome: None,
        loaded_nodes: std::mem::take(&mut state.loaded_nodes),
        option_exception: None,
        source_error: None,
    }
}

/// `HandleLoadInvConsoleCommand` through `DearchiveInventory`, `GetUserInfo`
/// and the loaded event's handler: the whole `load iar` command over the
/// archive bytes the caller supplies. The pin's `ArchiveHelpers.GetStream`
/// load-path resolution is [`load_iar_command_source`]; these bytes arrive
/// already read.
pub fn load_iar_command(
    args: &[&str],
    bytes: &[u8],
    inventory: &mut impl IarInventory,
    accounts: &mut impl IarAccounts,
    assets: &mut impl IarAssetStore,
) -> IarReport {
    let mut notices = Vec::new();
    let (command, user) = match handler_prefix(args, accounts, &mut notices) {
        Ok(pair) => pair,
        // The prefix already owns the lines it logged: its Err is the report
        // the handler returns, and the notices vector it took is empty.
        Err(report) => return *report,
    };
    run_command_load(notices, &command, user, bytes, inventory, accounts, assets)
}

/// The same command with the load path resolved as `GetStream` resolves it
/// (Q683): the `http` and `https` schemes fetch through `fetch`, the `file`
/// scheme and plain paths read the filesystem, and every refusal surfaces as
/// [`IarReport::source_error`]. The pin's order is the port's: the handler
/// logs the "Loading archive" line and `DearchiveInventory` resolves the user
/// first, and only then does the request constructor call
/// `ArchiveHelpers.GetStream` (`InventoryArchiveReadRequest.cs` 147). A
/// source exception leaves the handler — only `InventoryArchiverException`
/// is caught (`InventoryArchiverModule.cs` 423) — so no event fires and
/// nothing is placed, after the lines already logged.
pub fn load_iar_command_source(
    args: &[&str],
    inventory: &mut impl IarInventory,
    accounts: &mut impl IarAccounts,
    fetch: &mut impl IarFetch,
    assets: &mut impl IarAssetStore,
) -> IarReport {
    let mut notices = Vec::new();
    let (command, user) = match handler_prefix(args, accounts, &mut notices) {
        Ok(pair) => pair,
        Err(report) => return *report,
    };
    let bytes = match open_load_path(&command.load_path, fetch) {
        Ok(bytes) => bytes,
        Err(error) => {
            return IarReport {
                notices,
                outcome: None,
                loaded_nodes: Vec::new(),
                option_exception: None,
                source_error: Some(error),
            };
        }
    };
    run_command_load(notices, &command, user, &bytes, inventory, accounts, assets)
}

/// The report the handler returns when the line or the lookup ended it: no
/// event, no nodes, no option exception — the caller keeps the notices the
/// prefix already logged.
fn early_report(notices: Vec<Notice>) -> IarReport {
    IarReport {
        notices,
        outcome: None,
        loaded_nodes: Vec::new(),
        option_exception: None,
        source_error: None,
    }
}

/// The handler's prefix: the line's parse, the "Loading archive" line and the
/// user lookup. `Err` carries the report the handler returns as-is — the
/// usage line, the escaped `OptionException`, or the failed lookup's lines —
/// boxed: the report is the handler's full-size return value, and every Err
/// path is an early exit the callers unbox at once.
fn handler_prefix(
    args: &[&str],
    accounts: &mut impl IarAccounts,
    notices: &mut Vec<Notice>,
) -> Result<(LoadIarCommand, IarUser), Box<IarReport>> {
    let command = match console::parse_load_iar(args) {
        LoadIarParse::Ready(command) => command,
        LoadIarParse::Usage => {
            notices.push(Notice::error(USAGE));
            return Err(Box::new(early_report(std::mem::take(notices))));
        }
        LoadIarParse::Option { message } => {
            // The pin lets the `OptionException` leave the handler.
            let mut report = early_report(std::mem::take(notices));
            report.option_exception = Some(message);
            return Err(Box::new(report));
        }
    };
    notices.push(Notice::information(format!(
        "[INVENTORY ARCHIVER]: Loading archive {0} to inventory path {1} for {2} {3}",
        command.load_path, command.inv_path, command.first, command.last
    )));
    let Some(user) = get_user_info(
        &command.first,
        &command.last,
        &command.password,
        accounts,
        notices,
    ) else {
        // The console command calls the path overload of `DearchiveInventory`
        // (341–388), which has no else branch: a failed `GetUserInfo` leaves no
        // line of its own. The "User … not found" line belongs to the Stream
        // overload (293–340) the console never calls.
        return Err(Box::new(early_report(std::mem::take(notices))));
    };
    Ok((command, user))
}

/// The command's walk and event: `Execute` over the bytes, the loaded
/// event's outcome and lines, and the report. Both command entry points end
/// here, so a byte-supplied caller and a load-path caller log and place
/// identically.
fn run_command_load(
    notices: Vec<Notice>,
    command: &LoadIarCommand,
    user: IarUser,
    bytes: &[u8],
    inventory: &mut impl IarInventory,
    accounts: &mut impl IarAccounts,
    assets: &mut impl IarAssetStore,
) -> IarReport {
    let mut notices = notices;
    let mut state = load::State::new(command.merge, user);
    let result = load::execute(
        bytes,
        &command.inv_path,
        &mut state,
        inventory,
        accounts,
        assets,
        &mut notices,
    );
    let loaded_nodes = std::mem::take(&mut state.loaded_nodes);
    let outcome = match result {
        Ok(load::ExecuteOutcome::Completed(items_ok)) => {
            let outcome = IarOutcome {
                succeeded: true,
                load_count: items_ok,
                exception: None,
            };
            // The completion lines carry the stored account's names, as
            // `LoadInvConsoleCommandCompleted` (523–545) formats
            // `userInfo.FirstName`/`LastName`: the lookup matched the typed
            // text case-insensitively on the grid's database, and the log
            // names the account it found, not the text that found it.
            notices.push(Notice::information(format!(
                "[INVENTORY ARCHIVER]: Loaded {0} items from archive {1} for {2} {3}",
                items_ok, command.inv_path, state.user.first, state.user.last
            )));
            Some(outcome)
        }
        // The inventory path resolved to nothing: `Execute` returned before
        // the event, so the handler logs nothing more.
        Ok(load::ExecuteOutcome::Skipped) => None,
        Err(error) => {
            let message = error.message;
            notices.push(Notice::error(format!(
                "[INVENTORY ARCHIVER]: Archive load for {0} {1} failed - {2}",
                state.user.first, state.user.last, message
            )));
            Some(IarOutcome {
                succeeded: false,
                load_count: 0,
                exception: Some(message),
            })
        }
    };
    IarReport {
        notices,
        outcome,
        loaded_nodes,
        option_exception: None,
        source_error: None,
    }
}

/// `GetUserInfo`: the account the name resolves to, once the password checks.
/// Both console commands run it, so the three texts arrive as the typed strings
/// rather than as either command's record.
pub(super) fn get_user_info(
    first: &str,
    last: &str,
    password: &str,
    accounts: &mut impl IarAccounts,
    notices: &mut Vec<Notice>,
) -> Option<IarUser> {
    let Some(account) = accounts.get_user_by_name(first, last) else {
        notices.push(Notice::error(format!(
            "[INVENTORY ARCHIVER]: Failed to find user info for {0} {1}",
            first, last
        )));
        return None;
    };
    // The command presents the MD5 of the password; `Authenticate` answers a
    // token, and the empty string is the wrong password.
    let encpass = md5_hex(password);
    match accounts.authenticate(account.id, &encpass) {
        Err(message) => {
            notices.push(Notice::error(format!(
                "[INVENTORY ARCHIVER]: Could not authenticate password, {message}"
            )));
            None
        }
        Ok(token) if token.is_empty() => {
            notices.push(Notice::error(format!(
                "[INVENTORY ARCHIVER]: Password for user {0} {1} incorrect.  Please try again.",
                first, last
            )));
            None
        }
        Ok(_) => Some(account),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn md5_hex_matches_the_known_vectors() {
        assert_eq!(md5_hex(""), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(md5_hex("abc"), "900150983cd24fb0d6963f7d28e17f72");
    }

    #[test]
    fn ascii_decode_maps_high_bytes_to_the_question_mark() {
        assert_eq!(
            ascii_decode(&[b'A', 0xC3, 0xA9, 0x7F]),
            vec![b'A', b'?', b'?', 0x7F]
        );
    }

    #[test]
    fn level_names_match_the_logging_enums() {
        assert_eq!(Level::Error.as_str(), "Error");
        assert_eq!(Level::Warning.as_str(), "Warning");
        assert_eq!(Level::Information.as_str(), "Information");
        assert_eq!(Level::Debug.as_str(), "Debug");
    }

    /// A name lookup that matches the grid's database: the typed text finds
    /// the account case-insensitively, so the completion lines must name the
    /// account, not the text. `TestAccounts` matches exactly and every
    /// fixture case types the stored spelling, so no recorded case can tell
    /// the two sources apart.
    struct CaseInsensitiveAccounts(Vec<IarUser>);

    impl IarAccounts for CaseInsensitiveAccounts {
        fn get_user_by_name(&mut self, first: &str, last: &str) -> Option<IarUser> {
            self.0
                .iter()
                .find(|user| {
                    user.first.eq_ignore_ascii_case(first) && user.last.eq_ignore_ascii_case(last)
                })
                .cloned()
        }
        fn authenticate(&mut self, _id: Uuid, _encpass: &str) -> Result<String, String> {
            Ok("token".to_owned())
        }
    }

    fn stored_user() -> IarUser {
        IarUser {
            id: Uuid::new_v4(),
            first: "Percy".to_owned(),
            last: "Shelley".to_owned(),
        }
    }

    fn root_folder_of(user: &IarUser) -> IarFolder {
        IarFolder {
            id: user.id,
            name: "My Inventory".to_owned(),
            owner: user.id,
            folder_type: FOLDER_TYPE_NONE,
            parent: Uuid::nil(),
            version: 1,
        }
    }

    /// The completion lines carry the stored account's names —
    /// `LoadInvConsoleCommandCompleted` (523–545) formats
    /// `userInfo.FirstName`/`LastName` — while the handler's own "Loading
    /// archive" line keeps the typed text, which the handler logs before the
    /// lookup. Both runs type the lowercase spelling of a stored "Percy
    /// Shelley", so the typed-text choice would log "percy shelley" in a
    /// completion line and this test goes red.
    #[test]
    fn the_completion_lines_name_the_stored_account() {
        let argv = ["load", "iar", "percy", "shelley", "", "pw", "archive.iar"];

        // The success run: a valid gzip stream over nothing, so the walk
        // reads the first block as empty and completes with the item count
        // at zero and the success line firing.
        let empty_gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default())
            .finish()
            .expect("the empty stream does not finish");
        let user = stored_user();
        let mut inventory = super::testrig::MemoryInventory::new();
        inventory.seed_folder(root_folder_of(&user));
        let mut accounts = CaseInsensitiveAccounts(vec![user.clone()]);
        let mut assets = super::testrig::RecordingAssets::new();
        let report = load_iar_command(&argv, &empty_gz, &mut inventory, &mut accounts, &mut assets);
        let outcome = report.outcome.expect("the run fired no event");
        assert!(outcome.succeeded && outcome.load_count == 0, "{outcome:?}");
        let loading = report
            .notices
            .iter()
            .find(|notice| {
                notice
                    .message
                    .starts_with("[INVENTORY ARCHIVER]: Loading archive")
            })
            .expect("no loading line");
        assert!(
            loading.message.ends_with("for percy shelley"),
            "{}",
            loading.message
        );
        let done = report
            .notices
            .iter()
            .find(|notice| {
                notice
                    .message
                    .starts_with("[INVENTORY ARCHIVER]: Loaded 0 items")
            })
            .expect("no completion line");
        assert!(
            done.message.ends_with("for Percy Shelley"),
            "{}",
            done.message
        );

        // The failure run: bytes that are not a gzip stream fail the walk,
        // and the failed line names the account the same way.
        let user = stored_user();
        let mut inventory = super::testrig::MemoryInventory::new();
        inventory.seed_folder(root_folder_of(&user));
        let mut accounts = CaseInsensitiveAccounts(vec![user]);
        let mut assets = super::testrig::RecordingAssets::new();
        let report = load_iar_command(
            &argv,
            b"not a gzip stream",
            &mut inventory,
            &mut accounts,
            &mut assets,
        );
        let outcome = report.outcome.expect("the run fired no event");
        assert!(!outcome.succeeded, "{outcome:?}");
        let done = report
            .notices
            .iter()
            .find(|notice| {
                notice
                    .message
                    .starts_with("[INVENTORY ARCHIVER]: Archive load for")
            })
            .expect("no failed line");
        assert!(
            done.message
                .starts_with("[INVENTORY ARCHIVER]: Archive load for Percy Shelley failed - "),
            "{}",
            done.message
        );
    }
}

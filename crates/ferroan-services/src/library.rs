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
//   Source/OpenSim.Services.InventoryService/LibraryService.cs
//   KanikaBreed/OpenSim-Tranquillity @ 40432e0f83d3802434f898a4e28687bd977d5cf5
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! The in-process inventory library. Tranquillity reads Nini XML here; it is
//! not an HTTP Robust service. A missing file keeps the root folder.
//!
//! Every file is decoded in its XML encoding (BOM, then the declaration, then
//! UTF-8) and parsed as one document before any of its sections is applied,
//! the way `LibraryService.LoadFromFile` does at the pin
//! (Source/OpenSim.Services.InventoryService/LibraryService.cs:250 parses the
//! document and :257 catches the reader's error). A file the pin's reader
//! would refuse — bytes that are not valid in their encoding, a document that
//! is not well-formed XML, a name the pin's table does not allow, a root that
//! is not the element `Nini`, a `Section` or `Key` without its `Name` or
//! `Value` attribute, a section that repeats a key — is refused per file with
//! [`LibraryError::Malformed`] and contributes
//! no section: a refused control file fails [`Library::open`] and the region
//! keeps its root-only library, and a refused folders or items file is logged
//! and skipped beside the files that load.
//!
//! Q28f moved this module from `ferroan-region` to `ferroan-services`
//! unchanged, so `ferroan-robust` can load the same tree in process: Robust's
//! login loads `[LoginService] LibraryService` in process
//! (Source/OpenSim.Services.LLLoginService/LLLoginService.cs:278-284; the
//! service reads `[LibraryService] LibraryName` and `DefaultLibrary` at
//! LibraryService.cs:90-94). `ferroan-region` re-exports the module and its
//! fetch caps read it as before; the login consumer is P1.13. The tree read
//! from the shipped `Libraries.xml` is compared with the pin's `GetAllFolders`
//! (LibraryService.cs:273) and `GetMultipleItems` (:304) through
//! `tools/library-oracle` and `fixtures/library/tree.json`.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use ferroan_diag::{
    self, Kind, LIBRARY_ELEMENT_ATTRS, LIBRARY_ELEMENT_DEPTH, LIBRARY_ENTITIES,
    LIBRARY_ENTITY_BYTES, LIBRARY_ENTITY_DEPTH, LIBRARY_FILE_BYTES, LIBRARY_FILES,
    LIBRARY_NS_DECLS, LIBRARY_TOTAL_BYTES,
};
use uuid::Uuid;

const OWNER_TEXT: &str = "11111111-1111-0000-0000-000100bba000";
const ROOT_TEXT: &str = "00000112-000f-0000-0000-000100bba000";

fn library_uuid(text: &str) -> Uuid {
    // INFALLIBLE: OWNER_TEXT and ROOT_TEXT are the fixed library UUIDs in this file.
    #[allow(clippy::expect_used)]
    Uuid::parse_str(text).expect("library uuid")
}
const BASE_PERMISSIONS: u32 = 0x9e000;
const EVERYONE_PERMISSIONS: u32 = 0x9a000;
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_FILES: usize = 64;
const MAX_TOTAL_BYTES: u64 = 8 * 1024 * 1024;
// The entity bounds of one document's DOCTYPE subset. The pin's reader has
// none: a reference cycle exhausts its stack, and a wide expansion loads
// (probes: dtd-chain-1000 and the 2 MB expansion). Ferroan bounds what a
// subset may store, what a value may nest, and what an expansion may
// contribute (docs/LIMITS.md).
const MAX_ENTITIES: usize = 1024;
const MAX_ENTITY_DEPTH: usize = 64;
const MAX_ENTITY_EXPANSION: u64 = 2 * 1024 * 1024;
// The open-element depth of one document. The pin's reader has no depth
// cap; the file-byte allowance bounds the file but not the nesting, and
// every open element holds a record far larger than the start tag that
// opened it: 2 MiB of unclosed 3-byte tags would otherwise stack about
// 700,000 records, tens of megabytes from a 2 MiB allowance. A document
// nesting unclosed elements past this depth is refused
// (docs/LIMITS.md, `library.element-depth`), the same shape as the OAR
// reader's `oar.xml-depth`.
const MAX_ELEMENT_DEPTH: usize = 64;
// The attribute count of one start tag, xmlns declarations included. The
// pin's reader has no cap either: the file-byte allowance bounds the file
// but not the count, and a second-pass review reproduced the shape it
// leaves — 260,000 distinct four-character-named attributes on the root
// tag of a 2.08 MB file took 127.6 s to read on the debug build, with the
// walk growing as the square of the count (32k attributes 2.0 s, 65k
// 8.1 s, 131k 32.6 s). A tag holding more than this many attributes is
// refused (docs/LIMITS.md, `library.element-attrs`), where the pin loads
// it (probe: attrs-300-distinct). The shipped library files of the pin
// carry at most two attributes per tag.
const MAX_ELEMENT_ATTRS: usize = 256;
// The total xmlns declarations the open elements of one document may carry
// together. Resolving a prefixed attribute walks the open elements'
// declarations in order, so one tag's attribute cost grows with the product
// of its attribute count and this total: the `library.element-attrs` and
// `library.element-depth` bounds keep each factor small but not the
// product, which a second-pass review's self-review reproduced — a 63-level
// nest of 256 declarations per level with 620 sibling tags of 256 prefixed
// attributes each took 10.768 s to read on the debug build (1.740 s at 100
// sibling tags: linear in the tag count, the product growing with the
// nest). A document whose open elements carry more than this many
// declarations is refused (docs/LIMITS.md, `library.ns-decls`), where the
// pin's reader has no cap and loads it. The shipped library files of the
// pin carry no xmlns declarations at all.
const MAX_NS_DECLS: usize = 64;

#[derive(Debug, thiserror::Error)]
pub enum LibraryError {
    #[error("library control file is missing")]
    Missing,
    #[error("library file is too large")]
    TooLarge,
    #[error("library file could not be read")]
    Io,
    /// The file is not a Nini library document the pinned reader would accept:
    /// the bytes are not valid in their XML encoding, or the document is not
    /// well-formed, or its root is not `Nini`, or a `Section`/`Key` element
    /// lacks its exact-case `Name`/`Value` attribute, or one section repeats a
    /// key. `LibraryService.LoadFromFile` skips such a file without applying
    /// any of its sections (LibraryService.cs:250 parses, :257 catches); the
    /// cases where the pin's reader throws something `LoadFromFile` does not
    /// catch (an undeclared prefix, a repeated key, a missing attribute)
    /// refuse the file here rather than take the process down.
    #[error("library file is not well-formed Nini XML")]
    Malformed,
}

#[derive(Clone, Debug)]
pub struct LibraryFolder {
    pub id: Uuid,
    pub parent_id: Uuid,
    pub name: String,
    pub type_code: i32,
    pub version: i32,
    pub owner: Uuid,
    pub children: Vec<Uuid>,
    pub items: Vec<Uuid>,
}

#[derive(Clone, Debug)]
pub struct LibraryItem {
    pub id: Uuid,
    pub asset_id: Uuid,
    pub folder: Uuid,
    pub name: String,
    pub description: String,
    pub asset_type: i32,
    pub inv_type: i32,
    pub current_permissions: u32,
    pub next_permissions: u32,
    pub everyone_permissions: u32,
    pub base_permissions: u32,
    pub group_permissions: u32,
    pub flags: u32,
    pub creator_id: String,
    pub owner: Uuid,
    pub group_id: Uuid,
    pub group_owned: bool,
    pub sale_price: i32,
    pub sale_type: i32,
    pub creation_date: i32,
}

#[derive(Clone, Debug)]
pub struct Library {
    loaded: bool,
    owner: Uuid,
    folders: Vec<LibraryFolder>,
    items: Vec<LibraryItem>,
    folder_at: HashMap<Uuid, usize>,
    item_at: HashMap<Uuid, usize>,
}

impl Library {
    pub fn absent() -> Self {
        Self {
            loaded: false,
            owner: Uuid::nil(),
            folders: Vec::new(),
            items: Vec::new(),
            folder_at: HashMap::new(),
            item_at: HashMap::new(),
        }
    }

    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    pub fn owner(&self) -> Uuid {
        self.owner
    }

    pub fn root_id(&self) -> Uuid {
        self.folders
            .first()
            .map(|folder| folder.id)
            .unwrap_or(Uuid::nil())
    }

    /// Load `DefaultLibrary`. Included files stay inside that file's directory.
    pub fn open(path: &Path, name: &str) -> Result<Self, LibraryError> {
        let owner = library_uuid(OWNER_TEXT);
        let root_id = library_uuid(ROOT_TEXT);
        let mut library = Self {
            loaded: true,
            owner,
            folders: vec![LibraryFolder {
                id: root_id,
                parent_id: Uuid::nil(),
                name: name.to_owned(),
                type_code: 8,
                version: 1,
                owner,
                children: Vec::new(),
                items: Vec::new(),
            }],
            items: Vec::new(),
            folder_at: HashMap::from([(root_id, 0)]),
            item_at: HashMap::new(),
        };
        if !path.is_file() {
            return Err(LibraryError::Missing);
        }
        let mut files = 0usize;
        let mut total = 0u64;
        library.read_control(path, &mut files, &mut total)?;
        Ok(library)
    }

    pub fn root_only(name: &str) -> Self {
        let owner = library_uuid(OWNER_TEXT);
        let root_id = library_uuid(ROOT_TEXT);
        Self {
            loaded: true,
            owner,
            folders: vec![LibraryFolder {
                id: root_id,
                parent_id: Uuid::nil(),
                name: name.to_owned(),
                type_code: 8,
                version: 1,
                owner,
                children: Vec::new(),
                items: Vec::new(),
            }],
            items: Vec::new(),
            folder_at: HashMap::from([(root_id, 0)]),
            item_at: HashMap::new(),
        }
    }

    pub fn folder(&self, id: Uuid) -> Option<&LibraryFolder> {
        self.folder_at.get(&id).map(|index| &self.folders[*index])
    }

    pub fn item(&self, id: Uuid) -> Option<&LibraryItem> {
        self.item_at.get(&id).map(|index| &self.items[*index])
    }

    pub fn child_folders(&self, id: Uuid) -> Vec<&LibraryFolder> {
        self.folder(id)
            .map(|folder| {
                folder
                    .children
                    .iter()
                    .filter_map(|child| self.folder(*child))
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn child_items(&self, id: Uuid) -> Vec<&LibraryItem> {
        self.folder(id)
            .map(|folder| {
                folder
                    .items
                    .iter()
                    .filter_map(|item| self.item(*item))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Found items only, in request order. `None` when none of the ids exist.
    pub fn items_by_id(&self, ids: &[Uuid]) -> Option<Vec<&LibraryItem>> {
        let found: Vec<_> = ids.iter().filter_map(|id| self.item(*id)).collect();
        if found.is_empty() { None } else { Some(found) }
    }

    fn read_control(
        &mut self,
        path: &Path,
        files: &mut usize,
        total: &mut u64,
    ) -> Result<(), LibraryError> {
        let base = path.parent().unwrap_or(Path::new("."));
        for section in read_sections(path, files, total)? {
            if section.contains_key("RootVersion") {
                if let Some(root) = self.folders.first_mut() {
                    root.version = ushort_value(section.get("RootVersion"), root.version);
                }
                continue;
            }
            if let Some(folders) = contained(&section, "foldersFile", base) {
                self.read_folders(&folders, files, total)?;
            }
            if let Some(items) = contained(&section, "itemsFile", base) {
                self.read_items(&items, files, total)?;
            }
        }
        Ok(())
    }

    fn read_folders(
        &mut self,
        path: &Path,
        files: &mut usize,
        total: &mut u64,
    ) -> Result<(), LibraryError> {
        let sections = nested_sections(path, files, total)?;
        for section in sections {
            let id = uuid_value(section.get("folderID"), ROOT_TEXT);
            let parent = uuid_value(section.get("parentFolderID"), ROOT_TEXT);
            if self.folder_at.contains_key(&id) || !self.folder_at.contains_key(&parent) {
                continue;
            }
            let index = self.folders.len();
            self.folders.push(LibraryFolder {
                id,
                parent_id: parent,
                name: text_value(section.get("name"), "unknown"),
                type_code: short_value(section.get("type"), 8),
                version: ushort_value(section.get("version"), 1),
                owner: self.owner,
                children: Vec::new(),
                items: Vec::new(),
            });
            self.folder_at.insert(id, index);
            if let Some(parent_index) = self.folder_at.get(&parent).copied() {
                self.folders[parent_index].children.push(id);
            }
        }
        Ok(())
    }

    fn read_items(
        &mut self,
        path: &Path,
        files: &mut usize,
        total: &mut u64,
    ) -> Result<(), LibraryError> {
        let sections = nested_sections(path, files, total)?;
        for section in sections {
            let id = uuid_value(section.get("inventoryID"), ROOT_TEXT);
            let folder = uuid_value(section.get("folderID"), ROOT_TEXT);
            if self.item_at.contains_key(&id) || !self.folder_at.contains_key(&folder) {
                continue;
            }
            let name = text_value(section.get("name"), "");
            let inv_type = int_value(section.get("inventoryType"), 0);
            // GroupPermissions reads the basePermissions key, with default 0.
            let group = long_value(section.get("basePermissions"), 0);
            let item = LibraryItem {
                id,
                asset_id: uuid_value(section.get("assetID"), &id.to_string()),
                folder,
                description: text_value(section.get("description"), &name),
                name,
                inv_type,
                asset_type: int_value(section.get("assetType"), inv_type),
                current_permissions: long_value(
                    section.get("currentPermissions"),
                    BASE_PERMISSIONS,
                ),
                next_permissions: long_value(section.get("nextPermissions"), BASE_PERMISSIONS),
                everyone_permissions: long_value(
                    section.get("everyonePermissions"),
                    EVERYONE_PERMISSIONS,
                ),
                base_permissions: long_value(section.get("basePermissions"), BASE_PERMISSIONS),
                group_permissions: group,
                flags: int_value(section.get("flags"), 0) as u32,
                creator_id: self.owner.to_string(),
                owner: self.owner,
                group_id: Uuid::nil(),
                group_owned: false,
                sale_price: 0,
                sale_type: 0,
                // InventoryItemBase initializes CreationDate to unix seconds at
                // construction. The library XML does not store a date.
                creation_date: unix_now(),
            };
            let index = self.items.len();
            self.items.push(item);
            self.item_at.insert(id, index);
            if let Some(folder_index) = self.folder_at.get(&folder).copied() {
                self.folders[folder_index].items.push(id);
            }
        }
        Ok(())
    }
}

fn contained(section: &HashMap<String, String>, key: &str, base: &Path) -> Option<PathBuf> {
    let relative = section.get(key)?.trim();
    if relative.is_empty() {
        return None;
    }
    let path = Path::new(relative);
    if path.is_absolute()
        || path
            .components()
            .any(|part| matches!(part, Component::ParentDir))
    {
        return None;
    }
    Some(base.join(path))
}

/// Read a folders or items file named by the control file. A missing file
/// contributes no section, and a file the pin's reader would refuse is
/// reported through ferroan-diag with its path and skipped beside the files
/// that load: `LibraryService.LoadFromFile` is called once per file
/// (LibraryService.cs:156-160), one file's parse error drops only that file,
/// and the pin's log line names the refused file (LibraryService.cs:257-259,
/// `m_log.LogError` with the path).
fn nested_sections(
    path: &Path,
    files: &mut usize,
    total: &mut u64,
) -> Result<Vec<HashMap<String, String>>, LibraryError> {
    match read_sections(path, files, total) {
        Ok(sections) => Ok(sections),
        Err(LibraryError::Missing) => Ok(Vec::new()),
        Err(LibraryError::Malformed) => {
            // The error value stays path-less; the report carries the path
            // that identifies the skipped file. The file name comes from the
            // control file's attribute values, which may carry control
            // characters, and the diagnostic ring keeps one line per record.
            ferroan_diag::log_boundary(
                "library",
                &format!(
                    "{} was refused and skipped: {}",
                    one_line_path(path),
                    LibraryError::Malformed
                ),
            );
            Ok(Vec::new())
        }
        Err(error) => Err(error),
    }
}

/// The path as one report line: control characters become spaces, as the
/// diagnostic ring's own route field does.
fn one_line_path(path: &Path) -> String {
    path.display()
        .to_string()
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect()
}

fn read_sections(
    path: &Path,
    files: &mut usize,
    total: &mut u64,
) -> Result<Vec<HashMap<String, String>>, LibraryError> {
    if *files >= MAX_FILES {
        ferroan_diag::refuse(
            LIBRARY_FILES,
            Kind::Hard,
            MAX_FILES as u64,
            (*files as u64).saturating_add(1),
            "library",
        );
        return Err(LibraryError::TooLarge);
    }
    // The type check has to happen before the open: on Unix, opening a
    // named pipe for reading waits for a writer that may never come, and a
    // folders or items file that is one would stall the region on exactly
    // that wait (the control file's path is checked in `Library::open`).
    // `File.Exists` is true for a pipe at the pin, so the pin goes on to
    // wait; Ferroan refuses a nonregular input at once instead. The stat
    // races a replacement, so the handle's metadata and the bounded read
    // below still enforce the allowances on what was actually opened.
    let before = fs::metadata(path).map_err(|error| match error.kind() {
        std::io::ErrorKind::NotFound => LibraryError::Missing,
        _ => LibraryError::Io,
    })?;
    if !before.is_file() {
        return Err(LibraryError::Missing);
    }
    // Open once and read the same handle. The path can be replaced or grown
    // between the size check and the read, so the metadata length below is
    // only an early refusal; the bounded read is what enforces the two
    // allowances.
    let mut file = File::open(path).map_err(|error| match error.kind() {
        std::io::ErrorKind::NotFound => LibraryError::Missing,
        _ => LibraryError::Io,
    })?;
    let meta = file.metadata().map_err(|_| LibraryError::Io)?;
    if !meta.is_file() {
        return Err(LibraryError::Missing);
    }
    if meta.len() > MAX_FILE_BYTES {
        ferroan_diag::refuse(
            LIBRARY_FILE_BYTES,
            Kind::Hard,
            MAX_FILE_BYTES,
            meta.len(),
            "library",
        );
        return Err(LibraryError::TooLarge);
    }
    let next_total = total.saturating_add(meta.len());
    if next_total > MAX_TOTAL_BYTES {
        ferroan_diag::refuse(
            LIBRARY_TOTAL_BYTES,
            Kind::Hard,
            MAX_TOTAL_BYTES,
            next_total,
            "library",
        );
        return Err(LibraryError::TooLarge);
    }
    let bytes = read_within(&mut file, MAX_FILE_BYTES, *total, MAX_TOTAL_BYTES)?;
    *files += 1;
    *total = total.saturating_add(bytes.len() as u64);
    let text = decode_library_text(&bytes)?;
    parse_nini(&text)
}

/// Read at most one byte past the tighter of the two allowances.
///
/// `file_limit` is one file. `total` is the bytes already accepted and
/// `total_limit` the aggregate. The extra byte is how an overrun of a file
/// that grew or was replaced after the metadata check is seen without reading
/// the rest of it. The report names the allowance that bound the read: the
/// per-file row when one file alone is over it, and the aggregate row when
/// the accepted total is what the file would break.
fn read_within<R: Read>(
    reader: &mut R,
    file_limit: u64,
    total: u64,
    total_limit: u64,
) -> Result<Vec<u8>, LibraryError> {
    let room = file_limit.min(total_limit.saturating_sub(total));
    let mut bytes = Vec::new();
    reader
        .take(room.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|_| LibraryError::Io)?;
    let read = bytes.len() as u64;
    if read > file_limit {
        ferroan_diag::refuse(LIBRARY_FILE_BYTES, Kind::Hard, file_limit, read, "library");
        return Err(LibraryError::TooLarge);
    }
    let next_total = total.saturating_add(read);
    if next_total > total_limit {
        ferroan_diag::refuse(
            LIBRARY_TOTAL_BYTES,
            Kind::Hard,
            total_limit,
            next_total,
            "library",
        );
        return Err(LibraryError::TooLarge);
    }
    Ok(bytes)
}

/// The encoding a library file is decoded in: the BOM, else what the file
/// starts with without a BOM, else the declaration, else UTF-8.
///
/// The declaration names the encoding the way the pin's reader takes it
/// (CheckEncoding in System.Private.Xml 10.0.14): `ucs-4` is the one name
/// it ignores and the BOM or the default stands (probes: edge-ucs4-over-
/// wide, edge-ucs4-over-8bit); `utf-16`, `ucs-2` and `iso-10646-UCS-2`
/// keep a UTF-16 BOM and are refused without one ("There is no Unicode
/// byte order mark", probe: decl-utf16-no-bom); `utf-8` takes the pin's
/// throwing decoder and refuses a byte that is not valid UTF-8 (probe:
/// invalid-utf8); `unicode-1-1-utf-8` takes the replacing one and loads
/// (probe: strict-unicode-1-1-utf-8); the registry's ASCII names replace a
/// byte of 0x80 or more with `?` (probe: dec8-ascii); and every other
/// name is refused unless it decodes the file to the same text the BOM or
/// the sniff marked (probes: enc8-*, encw-*, wide-*). A processing
/// instruction whose target only starts with `xml` is not the declaration,
/// and an `encoding` attribute inside one is no encoding decision (probe:
/// fix2-pi-xsl-encoding-attr). Bytes that are not valid in the chosen
/// encoding are [`LibraryError::Malformed`]. The result is valid UTF-8, so
/// the walker below slices it only at character boundaries.
fn decode_library_text(bytes: &[u8]) -> Result<String, LibraryError> {
    let (bom, rest) = split_bom(bytes);
    let current = bom.unwrap_or_else(|| sniff_xml(rest));
    if is_wide(current) {
        let text = decode_units(rest, current)?;
        let Some(name) = declared_in_text(&text)? else {
            return Ok(text);
        };
        return match declared_encoding(&name) {
            Some(Declared::KeepCurrent) => Ok(text),
            Some(Declared::Native16) if matches!(current, XmlText::Utf16Le | XmlText::Utf16Be) => {
                Ok(text)
            }
            Some(Declared::Utf16Le) if current == XmlText::Utf16Le => Ok(text),
            Some(Declared::Utf16Be) if current == XmlText::Utf16Be => Ok(text),
            Some(Declared::Utf32Le) if current == XmlText::Utf32Le => Ok(text),
            Some(Declared::Utf32Be) if current == XmlText::Utf32Be => Ok(text),
            _ => Err(LibraryError::Malformed),
        };
    }
    let encoding = match declared_in_bytes(rest)? {
        None => XmlText::Utf8,
        Some(name) => match declared_encoding(&name) {
            // `ucs-4` keeps the current encoding, which here is UTF-8; a
            // native name has no BOM to keep; the wide names re-decode
            // eight-bit bytes into something else, which the pin's reader
            // refuses; the names the registry does not carry are refused
            // outright.
            Some(Declared::KeepCurrent) | Some(Declared::Utf8Strict) => XmlText::Utf8,
            Some(Declared::Utf8Replace) => XmlText::Utf8Replace,
            Some(Declared::Ascii) => XmlText::Ascii,
            Some(Declared::Latin1) => XmlText::Latin1,
            None
            | Some(
                Declared::Native16
                | Declared::Utf16Le
                | Declared::Utf16Be
                | Declared::Utf32Le
                | Declared::Utf32Be,
            ) => return Err(LibraryError::Malformed),
        },
    };
    decode_units(rest, encoding)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum XmlText {
    Utf8,
    Utf8Replace,
    Utf16Le,
    Utf16Be,
    Utf32Le,
    Utf32Be,
    Latin1,
    Ascii,
}

/// What a declared encoding name means to the pin's reader.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Declared {
    /// `ucs-4`: the one name CheckEncoding ignores; the BOM or the default
    /// stands.
    KeepCurrent,
    /// `utf-16`, `ucs-2`, `iso-10646-ucs-2`: keep a UTF-16 BOM, refuse
    /// without one.
    Native16,
    /// `utf-8`: the pin's throwing UTF-8 decoder.
    Utf8Strict,
    /// `unicode-1-1-utf-8`: the replacing UTF-8 decoder.
    Utf8Replace,
    Ascii,
    Latin1,
    Utf16Le,
    Utf16Be,
    Utf32Le,
    Utf32Be,
}

fn split_bom(bytes: &[u8]) -> (Option<XmlText>, &[u8]) {
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE, 0x00, 0x00]) {
        return (Some(XmlText::Utf32Le), rest);
    }
    if let Some(rest) = bytes.strip_prefix(&[0x00, 0x00, 0xFE, 0xFF]) {
        return (Some(XmlText::Utf32Be), rest);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return (Some(XmlText::Utf16Le), rest);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return (Some(XmlText::Utf16Be), rest);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return (Some(XmlText::Utf8), rest);
    }
    (None, bytes)
}

/// No BOM. `3C 00 00 00` is UTF-32 LE and `00 00 00 3C` is UTF-32 BE. Two
/// ASCII units with zero high bytes are UTF-16, which is how a file that
/// starts at `<Nini` is recognized without a declaration (probes:
/// utf16le-no-bom-nodecl, utf16be-no-bom-nodecl). Bytes that match no wide
/// pattern are UTF-8, and the declaration below still gets its say.
fn sniff_xml(bytes: &[u8]) -> XmlText {
    if bytes.len() >= 4 && bytes.starts_with(&[0x00, 0x00, 0x00, 0x3C]) {
        return XmlText::Utf32Be;
    }
    if bytes.len() >= 4 && bytes.starts_with(&[0x3C, 0x00, 0x00, 0x00]) {
        return XmlText::Utf32Le;
    }
    if bytes.len() >= 4 && bytes[0] != 0 && bytes[1] == 0 && bytes[2] != 0 && bytes[3] == 0 {
        return XmlText::Utf16Le;
    }
    if bytes.len() >= 4 && bytes[0] == 0 && bytes[1] != 0 && bytes[2] == 0 && bytes[3] != 0 {
        return XmlText::Utf16Be;
    }
    XmlText::Utf8
}

fn is_wide(encoding: XmlText) -> bool {
    matches!(
        encoding,
        XmlText::Utf16Le | XmlText::Utf16Be | XmlText::Utf32Le | XmlText::Utf32Be
    )
}

fn declared_in_bytes(bytes: &[u8]) -> Result<Option<String>, LibraryError> {
    if !bytes.starts_with(b"<?xml") {
        return Ok(None);
    }
    // The target must end at `xml`: `<?xml-stylesheet` and `<?xmlfoo` are
    // processing instructions, not the declaration, and an `encoding`
    // attribute inside one is no encoding decision (probe:
    // fix2-pi-xsl-encoding-attr). A byte that continues a name keeps the
    // target longer than `xml`; a multi-byte lead byte counts as one here,
    // and a target that is exactly `xml` with a character the name table
    // does not allow after it is refused by the declaration scan below
    // either way.
    if bytes.get(5).is_some_and(|byte| is_name_byte(*byte)) {
        return Ok(None);
    }
    let Some(end) = bytes.windows(2).position(|pair| pair == b"?>") else {
        return Err(LibraryError::Malformed);
    };
    let prolog = std::str::from_utf8(&bytes[..end]).map_err(|_| LibraryError::Malformed)?;
    Ok(encoding_attribute(prolog))
}

/// A byte that continues a name at the byte level: an ASCII name byte or a
/// multi-byte lead byte. See [`declared_in_bytes`].
fn is_name_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.' | b':') || byte >= 0x80
}

fn declared_in_text(text: &str) -> Result<Option<String>, LibraryError> {
    if !text.starts_with("<?xml") {
        return Ok(None);
    }
    // The target must end at `xml`, by the name table; see
    // [`declared_in_bytes`].
    if text[5..].chars().next().is_some_and(is_name_char) {
        return Ok(None);
    }
    let Some(end) = text.find("?>") else {
        return Err(LibraryError::Malformed);
    };
    Ok(encoding_attribute(&text[..end]))
}

fn encoding_attribute(prolog: &str) -> Option<String> {
    let lower = prolog.to_ascii_lowercase();
    let mut from = 0;
    while let Some(found) = lower[from..].find("encoding") {
        let at = from + found;
        let after = at + "encoding".len();
        let before_ok = at == 0 || lower.as_bytes()[at - 1].is_ascii_whitespace();
        if before_ok {
            let tail = prolog[after..].trim_start();
            if let Some(rest) = tail.strip_prefix('=') {
                let rest = rest.trim_start();
                let quote = rest.chars().next()?;
                if quote == '"' || quote == '\'' {
                    let inner = &rest[quote.len_utf8()..];
                    let end = inner.find(quote)?;
                    return Some(inner[..end].to_owned());
                }
            }
        }
        from = after;
    }
    None
}

/// The .NET encoding registry the pin's reader consults: the
/// `EncodingTable.s_nameToCodePage` keys of System.Private.Xml 10.0.14,
/// matched case-insensitively and exactly, plus the `ucs-4` name
/// CheckEncoding special-cases before the registry. A name the registry
/// does not carry is refused — "System does not support 'X' encoding"
/// (probes: enc8-u_t_f_8, enc8-c_s_u_t_f_8) — and so are the registry keys
/// whose encodings .NET does not carry, `utf-7` and `unicode-1-1-utf-7`
/// (probe: enc8-utf-7).
fn declared_encoding(name: &str) -> Option<Declared> {
    match name.to_ascii_lowercase().as_str() {
        "ucs-4" => Some(Declared::KeepCurrent),
        "utf-16" | "ucs-2" | "iso-10646-ucs-2" => Some(Declared::Native16),
        "utf-8" => Some(Declared::Utf8Strict),
        "unicode-1-1-utf-8" => Some(Declared::Utf8Replace),
        "us-ascii" | "ascii" | "ansi_x3.4-1968" | "ansi_x3.4-1986" | "iso-ir-6" | "iso646-us"
        | "csascii" | "us" => Some(Declared::Ascii),
        "iso-8859-1" | "iso8859-1" | "iso_8859-1" | "iso_8859-1:1987" | "latin1" | "l1"
        | "cp819" | "ibm819" | "csisolatin1" | "iso-ir-100" => Some(Declared::Latin1),
        "unicode" | "utf-16le" => Some(Declared::Utf16Le),
        "utf-16be" | "unicodefffe" => Some(Declared::Utf16Be),
        "utf-32" | "utf-32le" => Some(Declared::Utf32Le),
        "utf-32be" => Some(Declared::Utf32Be),
        _ => None,
    }
}

fn decode_units(bytes: &[u8], encoding: XmlText) -> Result<String, LibraryError> {
    match encoding {
        XmlText::Utf8 => std::str::from_utf8(bytes)
            .map(str::to_owned)
            .map_err(|_| LibraryError::Malformed),
        // The pin's replacing UTF-8 decoder: an invalid sequence becomes
        // U+FFFD and the document loads (probe:
        // strict-unicode-1-1-utf-8).
        XmlText::Utf8Replace => Ok(String::from_utf8_lossy(bytes).into_owned()),
        // The pin's ASCII decoder replaces a byte of 0x80 or more with `?`
        // instead of refusing it (probe: dec8-ascii).
        XmlText::Ascii => Ok(bytes
            .iter()
            .map(|byte| if *byte < 0x80 { char::from(*byte) } else { '?' })
            .collect()),
        XmlText::Latin1 => Ok(bytes.iter().copied().map(char::from).collect()),
        XmlText::Utf16Le => decode_utf16(bytes, true),
        XmlText::Utf16Be => decode_utf16(bytes, false),
        XmlText::Utf32Le => decode_utf32(bytes, true),
        XmlText::Utf32Be => decode_utf32(bytes, false),
    }
}

fn decode_utf16(bytes: &[u8], little: bool) -> Result<String, LibraryError> {
    // A trailing odd byte is never delivered to the reader: the pin's parser
    // stops at the root element's close, so a complete document with one
    // trailing byte still loads (probe: utf16le-odd). A document cut short
    // fails the walk below, as the pin's reader fails it.
    let units = if bytes.len() % 2 == 1 {
        &bytes[..bytes.len() - 1]
    } else {
        bytes
    };
    let (pairs, _) = units.as_chunks::<2>();
    char::decode_utf16(pairs.iter().copied().map(|pair| {
        if little {
            u16::from_le_bytes(pair)
        } else {
            u16::from_be_bytes(pair)
        }
    }))
    .collect::<Result<String, _>>()
    .map_err(|_| LibraryError::Malformed)
}

fn decode_utf32(bytes: &[u8], little: bool) -> Result<String, LibraryError> {
    let units = if bytes.len().is_multiple_of(4) {
        bytes
    } else {
        &bytes[..bytes.len() - bytes.len() % 4]
    };
    let mut text = String::new();
    for chunk in units.as_chunks::<4>().0 {
        let unit = if little {
            u32::from_le_bytes(*chunk)
        } else {
            u32::from_be_bytes(*chunk)
        };
        text.push(char::from_u32(unit).ok_or(LibraryError::Malformed)?);
    }
    Ok(text)
}

/// One library document's sections, in document order, each a map of its
/// `Key` names to values.
///
/// The document is validated the way the pinned reader validates it. Nini
/// 0.9.2.16 hands the decoded text to the .NET XML reader, and
/// `LibraryService.LoadFromFile` skips a file whose document does not parse
/// (LibraryService.cs:250 loads the document before invoking the section
/// actions, :257 catches the reader's error), so no section of a refused file
/// is applied. The rules below are the ones the probe of that exact package
/// stack showed; a document that breaks any of them is
/// [`LibraryError::Malformed`] and contributes nothing:
///
/// - the document must be well-formed XML: one root element, every start tag
///   closed by its own end tag, comments, processing instructions, CDATA
///   sections and a DOCTYPE well-formed, and character data free of bare
///   `&`, stray `]]>` and characters XML does not allow;
/// - the DOCTYPE declaration appears at most once, and two attributes of one
///   element do not share an expanded name — the same local name under the
///   same namespace URI, whatever the prefix spelling;
/// - the DOCTYPE subset holds comments and declarations only, and the
///   document's entities resolve where it uses them: a general internal
///   entity contributes its value with the value's own references resolved
///   at use, the first declaration of a name wins, a parameter entity is no
///   general entity, and an external entity is refused in an attribute value
///   and contributes nothing in character data;
/// - the root element must be exactly `Nini`; its direct `Section` children
///   (exact case) become configs and must carry a `Name` attribute, and the
///   direct `Key` children of a config must carry `Name` and `Value`;
/// - a config must not repeat a key, and a repeated section name keeps the
///   first section: Nini adds a config before it reads the keys, so a repeat
///   merges into the first config and the later section's keys land on the
///   discarded object, still validated;
/// - every other element is ignored — a continued or longer name (`Keyé`,
///   `SectionExtra`), another case (`section`, `KEY`), a prefix
///   (`foo:Section`, prefix declared), a nested `Section`, or a `Key`'s
///   children — but its contents must still be well-formed and its prefixes
///   declared.
fn parse_nini(text: &str) -> Result<Vec<HashMap<String, String>>, LibraryError> {
    let mut ctx = Ctx::new();
    match parse_document(text, &mut ctx) {
        Some(sections) => Ok(sections),
        // A bound the file broke reports through ferroan-diag at the point
        // it was seen; the walk stops at the first one.
        None if ctx.limited => Err(LibraryError::TooLarge),
        None => Err(LibraryError::Malformed),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    /// Before the root element.
    Prolog,
    /// Inside the root element.
    Open,
    /// After the root element closed.
    Closed,
}

/// What the parser does with an open element's children.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    /// The `Nini` root: its direct `Section` children become configs.
    Root,
    /// A `Section` that is a direct child of the root: its direct `Key`
    /// children become that config's keys.
    Section,
    /// Any other element. It is validated, and nothing inside it is read.
    Ignored,
}

/// The document-scoped state the walker shares: the entities the DOCTYPE
/// subset declares, the characters an expansion may still contribute, and
/// whether a bound has refused the file.
struct Ctx<'a> {
    entities: Entities<'a>,
    /// The characters entity expansion may still contribute to this
    /// document (`library.entity-bytes`).
    left: u64,
    /// Set when a bound refuses the file, so `parse_nini` reports
    /// [`LibraryError::TooLarge`] instead of [`LibraryError::Malformed`].
    limited: bool,
}

impl<'a> Ctx<'a> {
    fn new() -> Self {
        Self {
            entities: Entities::new(),
            left: MAX_ENTITY_EXPANSION,
            limited: false,
        }
    }
}

/// The entities one document's DOCTYPE subset declares. The pin resolves a
/// reference when the document uses it, so a value keeps its references and
/// expands at use; the first declaration of a name wins (probe:
/// fix2-entity-redef), and an external entity is recorded by name and never
/// read (probes: fix2-entity-external, dtd-external-text).
struct Entities<'a> {
    internal: HashMap<&'a str, &'a str>,
    external: HashSet<&'a str>,
}

impl<'a> Entities<'a> {
    fn new() -> Self {
        Self {
            internal: HashMap::new(),
            external: HashSet::new(),
        }
    }
}

/// Store one declared entity under `name`, the first declaration of a name
/// winning. An internal entry carries the raw value; an external entry
/// records a name whose file is never read. Returns `None` when the subset
/// has stored the [`MAX_ENTITIES`] entries it may hold.
fn store_entity<'a>(ctx: &mut Ctx<'a>, name: &'a str, value: Option<&'a str>) -> Option<()> {
    if ctx.entities.internal.contains_key(name) || ctx.entities.external.contains(name) {
        return Some(());
    }
    let stored = ctx.entities.internal.len() + ctx.entities.external.len();
    if stored >= MAX_ENTITIES {
        limit_hit(
            ctx,
            LIBRARY_ENTITIES,
            MAX_ENTITIES as u64,
            (stored + 1) as u64,
        );
        return None;
    }
    match value {
        Some(value) => {
            ctx.entities.internal.insert(name, value);
        }
        None => {
            ctx.entities.external.insert(name);
        }
    }
    Some(())
}

/// Report the bound a file broke and mark the refusal, so the walk stops
/// and `parse_nini` reports [`LibraryError::TooLarge`].
fn limit_hit(ctx: &mut Ctx<'_>, id: &'static str, configured: u64, observed: u64) {
    ferroan_diag::refuse(id, Kind::Hard, configured, observed, "library");
    ctx.limited = true;
}

/// Take `count` characters from the expansion allowance, reporting the
/// bound when the document has none left.
fn spend(ctx: &mut Ctx<'_>, count: usize) -> bool {
    let count = count as u64;
    if count > ctx.left {
        limit_hit(
            ctx,
            LIBRARY_ENTITY_BYTES,
            MAX_ENTITY_EXPANSION,
            MAX_ENTITY_EXPANSION
                .saturating_sub(ctx.left)
                .saturating_add(count),
        );
        ctx.left = 0;
        return false;
    }
    ctx.left -= count;
    true
}

struct Open<'a> {
    name: &'a str,
    role: Role,
    /// The namespace prefixes this element declares with `xmlns:p`, each
    /// with the URI it binds.
    decls: Vec<(&'a str, String)>,
}

struct Attr<'a> {
    name: &'a str,
    /// The value with character references decoded and the literal characters
    /// kept, as the pin's reader presents it.
    value: String,
}

struct Tag<'a> {
    name: &'a str,
    attrs: Vec<Attr<'a>>,
    /// The namespace prefixes this element declares, each with the URI it
    /// binds.
    decls: Vec<(&'a str, String)>,
    self_closing: bool,
    /// The index past the tag's `>`, absolute in the document.
    end: usize,
}

/// The reserved namespace URIs the declarations themselves are checked
/// against. The pin's reader refuses a default `xmlns` bound to the reserved
/// URI and an `xmlns:xml` bound to anything else.
const XMLNS_NAMESPACE: &str = "http://www.w3.org/2000/xmlns/";
const XML_NAMESPACE: &str = "http://www.w3.org/XML/1998/namespace";

fn parse_document<'a>(text: &'a str, ctx: &mut Ctx<'a>) -> Option<Vec<HashMap<String, String>>> {
    let mut state = State::Prolog;
    let mut saw_doctype = false;
    let mut stack: Vec<Open<'_>> = Vec::new();
    let mut sections: Vec<HashMap<String, String>> = Vec::new();
    // The section names claimed so far, and the section being read with
    // whether the pin's reader keeps it. The names are owned: one small
    // string per Section element, and the file-byte allowance bounds how
    // many there can be.
    let mut seen_sections: HashSet<String> = HashSet::new();
    let mut current: Option<(bool, HashMap<String, String>)> = None;
    let mut index = 0usize;
    while index < text.len() {
        if text.as_bytes()[index] != b'<' {
            let end = scan_text(text, index, ctx)?;
            if state != State::Open && !text[index..end].bytes().all(is_xml_space) {
                // Character data outside the root: only whitespace is misc.
                return None;
            }
            index = end;
            continue;
        }
        let rest = &text[index..];
        let bytes = rest.as_bytes();
        if bytes.starts_with(b"<!--") {
            index += scan_comment(rest)?;
            continue;
        }
        if bytes.starts_with(b"<!") {
            if bytes.starts_with(b"<![CDATA[") {
                if state != State::Open {
                    return None;
                }
                index += rest.find("]]>")? + 3;
                continue;
            }
            if bytes.starts_with(b"<!DOCTYPE") {
                if state != State::Prolog {
                    // "DTD must be defined before the document root element"
                    // (probe: doctype-after-root).
                    return None;
                }
                if saw_doctype {
                    // "Cannot have multiple DTDs": a second declaration
                    // refuses the file even behind a comment (probe:
                    // fix1-two-doctype); one declaration beside comments and
                    // whitespace loads.
                    return None;
                }
                saw_doctype = true;
                index += scan_doctype(rest, ctx)?;
                continue;
            }
            // `<!ENTITY`, `<!ELEMENT` and friends only appear inside a
            // DOCTYPE subset; the pin's reader refuses them here.
            return None;
        }
        if bytes.starts_with(b"<?") {
            let (target, target_end) = scan_pi_target(rest)?;
            if target == "xml" {
                // The declaration is the first node of the document; a
                // second one, or one behind anything at all, is refused
                // (probes: second-decl, space-before-decl,
                // comment-before-decl).
                if index != 0 || state != State::Prolog {
                    return None;
                }
                index += scan_declaration(rest, ctx)?;
                continue;
            }
            if target.eq_ignore_ascii_case("xml") {
                // `<?XML ...?>` is not a declaration and not a legal
                // processing-instruction name (probe: upper-xml-decl).
                return None;
            }
            let end = rest[target_end..].find("?>")?;
            if rest[target_end..target_end + end].contains('\0') {
                return None;
            }
            index += target_end + end + 2;
            continue;
        }
        if bytes.starts_with(b"</") {
            let (name, end) = scan_end_tag(rest)?;
            if state != State::Open {
                return None;
            }
            let top = stack.last()?;
            if top.name != name {
                // A start tag closed by another name is not well-formed
                // (probe: mismatched-close).
                return None;
            }
            let open = stack.pop()?;
            match open.role {
                Role::Root => {
                    debug_assert!(current.is_none());
                    state = State::Closed;
                }
                // The role is set only with a current config.
                Role::Section => {
                    let (keep, map) = current.take()?;
                    if keep {
                        sections.push(map);
                    }
                }
                Role::Ignored => {}
            }
            index += end;
            continue;
        }
        let Tag {
            name,
            attrs,
            decls,
            self_closing,
            end,
        } = scan_start_tag(text, index, &stack, ctx)?;
        // Every non-self-closing start tag opens an element the walk holds
        // until its close tag, and the record it holds outweighs the tag:
        // past the depth bound the file is refused (docs/LIMITS.md,
        // `library.element-depth`), where the pin's reader refuses nothing.
        if !self_closing && stack.len() >= MAX_ELEMENT_DEPTH {
            limit_hit(
                ctx,
                LIBRARY_ELEMENT_DEPTH,
                MAX_ELEMENT_DEPTH as u64,
                (stack.len() + 1) as u64,
            );
            return None;
        }
        match state {
            State::Prolog => {
                if name != "Nini" {
                    // The pin's reader throws "Did not find Nini XML root
                    // node", past LoadFromFile's catch: the file contributes
                    // nothing (probes: foreign-root, upper-case, lower-case).
                    return None;
                }
                if self_closing {
                    state = State::Closed;
                } else {
                    state = State::Open;
                    stack.push(Open {
                        name,
                        role: Role::Root,
                        decls,
                    });
                }
            }
            State::Open => {
                let role = stack.last()?.role;
                if name == "Section" && role == Role::Root {
                    // A config. The pin's reader throws past its catch on a
                    // Section without its Name attribute (probe:
                    // section-no-name).
                    let section_name = attr_value(&attrs, "Name")?;
                    // Nini adds a config to the collection before it loads
                    // the section's keys, and a repeated name merges the
                    // empty config into the first and leaves the later
                    // section's keys on the discarded object
                    // (ConfigCollection.Add, nini-core 0.9.2.16): the first
                    // section of a name stands, and the repeat is still
                    // validated — its keys throw past the pin's catch on a
                    // repeated key or a missing attribute, which Ferroan
                    // refuses (probe: fix3-dup-section).
                    let keep = seen_sections.insert(section_name.to_owned());
                    if self_closing {
                        if keep {
                            sections.push(HashMap::new());
                        }
                    } else {
                        current = Some((keep, HashMap::new()));
                        stack.push(Open {
                            name,
                            role: Role::Section,
                            decls,
                        });
                    }
                } else if name == "Key" && role == Role::Section {
                    // The direct keys of a config. A Key without Name or
                    // Value, or with the attribute names in another case,
                    // throws past the catch (probes: key-no-name,
                    // key-no-value, attr-lower, attr-upper).
                    let key = attr_value(&attrs, "Name")?.to_owned();
                    let value = attr_value(&attrs, "Value")?.to_owned();
                    let (_, section) = current.as_mut()?;
                    if section.insert(key, value).is_some() {
                        // The pin's dictionary add throws on a repeated key
                        // (probe: duplicate-keys).
                        return None;
                    }
                    if !self_closing {
                        // A Key's children are not the config's keys (probe:
                        // key-with-children, key-inside-key).
                        stack.push(Open {
                            name,
                            role: Role::Ignored,
                            decls,
                        });
                    }
                } else if !self_closing {
                    // A nested Section, a Key outside a config, and every
                    // other name: ignored, contents still validated (probes:
                    // nested-sections, key-at-root, section-inside-foo,
                    // lower-section, section-extra, upper-key,
                    // prefixed-section, key-acute).
                    stack.push(Open {
                        name,
                        role: Role::Ignored,
                        decls,
                    });
                }
            }
            // A second root element: "There are multiple root elements"
            // (probe: two-roots).
            State::Closed => return None,
        }
        // `end` is absolute in the document: the index past the tag's `>`.
        index = end;
    }
    match state {
        State::Prolog | State::Open => None,
        State::Closed => {
            debug_assert!(current.is_none());
            Some(sections)
        }
    }
}

/// The prefixes an element declares, each with the URI it binds, with the
/// rules the pin's reader enforces on the declarations themselves: one
/// default `xmlns`, no `xmlns:xmlns`, no repeated prefix on one element, and
/// `xmlns:xml` only with the XML namespace. The URIs are compared when an
/// attribute's expanded name is built: two prefixes bound to one URI give
/// their attributes one name, which a second one duplicates.
fn declarations<'a>(attrs: &[Attr<'a>]) -> Option<Vec<(&'a str, String)>> {
    let mut decls: Vec<(&str, String)> = Vec::new();
    let mut prefixes: HashSet<&str> = HashSet::new();
    let mut saw_default = false;
    for attr in attrs {
        if attr.name == "xmlns" {
            if saw_default || attr.value == XMLNS_NAMESPACE {
                return None;
            }
            saw_default = true;
        } else if let Some(local) = attr.name.strip_prefix("xmlns:") {
            if !part_starts(local) || local == "xmlns" {
                return None;
            }
            if local == "xml" && attr.value != XML_NAMESPACE {
                return None;
            }
            // The repeated-prefix check is a set insert, not a walk of the
            // declarations: the count bound
            // ([`MAX_ELEMENT_ATTRS`]) keeps either small, and the set keeps
            // the shape linear (the second-pass review).
            if !prefixes.insert(local) {
                return None;
            }
            decls.push((local, attr.value.clone()));
        }
    }
    Some(decls)
}

/// The URI `prefix` resolves to: `xml` always, and anything else an `xmlns:p`
/// declaration on this element or on an open ancestor. The pin's reader
/// refuses an undeclared prefix (probe: undeclared-prefix).
fn resolve_prefix<'a>(
    prefix: &str,
    own: &'a [(&str, String)],
    stack: &'a [Open<'_>],
) -> Option<&'a str> {
    if prefix == "xml" {
        return Some(XML_NAMESPACE);
    }
    if let Some((_, uri)) = own.iter().find(|(declared, _)| *declared == prefix) {
        return Some(uri.as_str());
    }
    for open in stack.iter().rev() {
        if let Some((_, uri)) = open.decls.iter().find(|(declared, _)| *declared == prefix) {
            return Some(uri.as_str());
        }
    }
    None
}

/// The value of the exact-case attribute `name`.
fn attr_value<'b>(attrs: &'b [Attr<'_>], name: &str) -> Option<&'b str> {
    attrs
        .iter()
        .find(|attr| attr.name == name)
        .map(|attr| attr.value.as_str())
}

/// One start tag: its name, its attributes scanned and validated, the
/// prefixes it declares, and where it ends. Every attribute is validated even
/// on an element the parser ignores: the pin's reader refuses an unquoted,
/// duplicated or value-less attribute, a bare `<` or an undefined entity in a
/// value, and a prefix nothing declares, wherever the element sits (probes:
/// unquoted-attr, dup-attr, attr-no-value, lt-in-attr,
/// undefined-entity-attr, undeclared-prefix).
fn scan_start_tag<'a>(
    text: &'a str,
    start: usize,
    stack: &[Open<'a>],
    ctx: &mut Ctx<'a>,
) -> Option<Tag<'a>> {
    debug_assert_eq!(text.as_bytes()[start], b'<');
    let rest = &text[start + 1..];
    let (name, mut index) = scan_name(rest)?;
    let split = split_qname(name)?;
    let mut attrs: Vec<Attr<'_>> = Vec::new();
    let mut self_closing = false;
    let end;
    loop {
        let mut spaced = false;
        while index < rest.len() && is_xml_space(rest.as_bytes()[index]) {
            spaced = true;
            index += 1;
        }
        if index >= rest.len() {
            // The tag never reaches its close.
            return None;
        }
        let byte = rest.as_bytes()[index];
        if byte == b'/' {
            if rest.as_bytes().get(index + 1) != Some(&b'>') {
                return None;
            }
            self_closing = true;
            end = index + 2;
            break;
        }
        if byte == b'>' {
            end = index + 1;
            break;
        }
        if !spaced {
            // Attributes are separated by whitespace.
            return None;
        }
        let (attr_name, next) = scan_name(&rest[index..])?;
        split_qname(attr_name)?;
        index += next;
        while index < rest.len() && is_xml_space(rest.as_bytes()[index]) {
            index += 1;
        }
        if rest.as_bytes().get(index) != Some(&b'=') {
            return None;
        }
        index += 1;
        while index < rest.len() && is_xml_space(rest.as_bytes()[index]) {
            index += 1;
        }
        let quote = *rest.as_bytes().get(index)?;
        if quote != b'"' && quote != b'\'' {
            return None;
        }
        index += 1;
        let (value_end, value) = scan_attr_value(&rest[index..], char::from(quote), ctx)?;
        index += value_end;
        // The pin's reader has no attribute bound, and the duplicate check
        // this loop used to carry walked every stored attribute per
        // attribute: a few hundred thousand tiny attributes on one element
        // turned a startup read into a square-law stall (the second-pass
        // review reproduced it). The count bound stops the scan at the
        // bound; the duplicate rule below keeps the refusal, on the
        // expanded-name set alone.
        if attrs.len() >= MAX_ELEMENT_ATTRS {
            limit_hit(
                ctx,
                LIBRARY_ELEMENT_ATTRS,
                MAX_ELEMENT_ATTRS as u64,
                (attrs.len() + 1) as u64,
            );
            return None;
        }
        attrs.push(Attr {
            name: attr_name,
            value,
        });
    }
    let decls = declarations(&attrs)?;
    // The walk below resolves every prefixed attribute by scanning the open
    // elements' declarations in order, so this total bounds what one tag's
    // attributes can cost (docs/LIMITS.md, `library.ns-decls`). A
    // self-closing tag's declarations never join the stack, so only a tag
    // that will open is checked.
    if !self_closing {
        let open: usize = stack.iter().map(|frame| frame.decls.len()).sum();
        if open + decls.len() > MAX_NS_DECLS {
            limit_hit(
                ctx,
                LIBRARY_NS_DECLS,
                MAX_NS_DECLS as u64,
                (open + decls.len()) as u64,
            );
            return None;
        }
    }
    if !split.0.is_empty() && resolve_prefix(split.0, &decls, stack).is_none() {
        return None;
    }
    // Two attributes whose expanded names agree — one local name under one
    // URI, whatever the prefix spelling — are one attribute twice: the
    // pin's reader refuses "'q:x' is a duplicate attribute name" wherever
    // the element sits (probe: fix1-dup-attr-ns). A different URI, or no
    // namespace against a namespace, is not a duplicate (probes:
    // fix1-dup-attr-other-uri, fix1-dup-attr-none-uri). Every prefixed
    // attribute must also resolve: an undeclared prefix is refused (probe:
    // undeclared-prefix).
    //
    // This set is the only duplicate check. It subsumes the exact-name
    // walk the scan loop used to carry: two byte-identical names expand to
    // one name and fail this insert, and the two `xmlns` spellings the set
    // skips are refused by [`declarations`] — a second default `xmlns`
    // there, and a repeated `xmlns:p` prefix there (probes: dup-attr,
    // fix1-dup-attr-ns).
    let mut seen: HashSet<(&str, &str)> = HashSet::new();
    for attr in &attrs {
        if attr.name == "xmlns" || attr.name.starts_with("xmlns:") {
            continue;
        }
        let (prefix, local) = split_qname(attr.name)?;
        let uri = if prefix.is_empty() {
            ""
        } else {
            resolve_prefix(prefix, &decls, stack)?
        };
        if !seen.insert((uri, local)) {
            return None;
        }
    }
    Some(Tag {
        name,
        attrs,
        decls,
        self_closing,
        end: start + 1 + end,
    })
}

/// One XML name: a name-start character and name characters, by the pin's
/// table. The continuation table carries the colon (0x0030–0x003A), so
/// `foo:bar` scans as one name and [`split_qname`] checks the two parts;
/// the start table carries no colon, so a name cannot begin with one
/// (probe: colon-start).
fn scan_name(text: &str) -> Option<(&str, usize)> {
    let mut chars = text.char_indices();
    let (first_at, first) = chars.next()?;
    if !is_name_start(first) {
        return None;
    }
    let mut end = first_at + first.len_utf8();
    for (at, ch) in chars {
        if !is_name_char(ch) {
            break;
        }
        end = at + ch.len_utf8();
    }
    Some((&text[..end], end))
}

/// The two parts of a prefixed name. An empty part or a second colon is not
/// a name the pin's reader accepts, and each part must start with a
/// name-start character.
fn split_qname(name: &str) -> Option<(&str, &str)> {
    let Some((prefix, local)) = name.split_once(':') else {
        return Some(("", name));
    };
    if local.is_empty() || local.contains(':') {
        return None;
    }
    if !part_starts(prefix) || !part_starts(local) {
        return None;
    }
    Some((prefix, local))
}

fn part_starts(part: &str) -> bool {
    part.chars().next().is_some_and(is_name_start)
}

/// The pin's reader checks name characters one UTF-16 code unit at a time
/// against .NET's name productions (`XmlCharType.IsStartNCNameCharXml4e`
/// and `IsNameCharXml4e` in System.Private.Xml 10.0.14): a start character
/// and a continuation character. These two ranges are that table, swept
/// over all 65536 code units by `tools/nini-oracle`'s name-table round and
/// recorded in `fixtures/nini/round.txt` on .NET 10.0.14, where the reader
/// agreed with the swept functions at every probed point (the round's
/// `verify` lines; probes: fix1-name-times, fix1-name-middot,
/// fix1-name-accent, fix1-name-pilcrow, name-cont-387, name-cont-36F). A
/// unit test compares them against the fixture. A code unit above U+FFFF
/// carries no name property in the table, so no name character is outside
/// the BMP. The continuation table carries the colon inside 0x0030–0x003A
/// and the start table carries no colon; an entity reference name refuses
/// a colon on top of the table ([`reference_name`], probes:
/// colon-ref-undeclared-attr, colon-ref-declared-attr-simple,
/// colon-ref-declared-text).
#[rustfmt::skip]
const NAME_START_RANGES: &[(u32, u32)] = &[
   (0x0041,0x005A), (0x005F,0x005F), (0x0061,0x007A), (0x00C0,0x00D6), (0x00D8,0x00F6), (0x00F8,0x0131),
   (0x0134,0x013E), (0x0141,0x0148), (0x014A,0x017E), (0x0180,0x01C3), (0x01CD,0x01F0), (0x01F4,0x01F5),
   (0x01FA,0x0217), (0x0250,0x02A8), (0x02BB,0x02C1), (0x0386,0x0386), (0x0388,0x038A), (0x038C,0x038C),
   (0x038E,0x03A1), (0x03A3,0x03CE), (0x03D0,0x03D6), (0x03DA,0x03DA), (0x03DC,0x03DC), (0x03DE,0x03DE),
   (0x03E0,0x03E0), (0x03E2,0x03F3), (0x0401,0x040C), (0x040E,0x044F), (0x0451,0x045C), (0x045E,0x0481),
   (0x0490,0x04C4), (0x04C7,0x04C8), (0x04CB,0x04CC), (0x04D0,0x04EB), (0x04EE,0x04F5), (0x04F8,0x04F9),
   (0x0531,0x0556), (0x0559,0x0559), (0x0561,0x0586), (0x05D0,0x05EA), (0x05F0,0x05F2), (0x0621,0x063A),
   (0x0641,0x064A), (0x0671,0x06B7), (0x06BA,0x06BE), (0x06C0,0x06CE), (0x06D0,0x06D3), (0x06D5,0x06D5),
   (0x06E5,0x06E6), (0x0905,0x0939), (0x093D,0x093D), (0x0958,0x0961), (0x0985,0x098C), (0x098F,0x0990),
   (0x0993,0x09A8), (0x09AA,0x09B0), (0x09B2,0x09B2), (0x09B6,0x09B9), (0x09DC,0x09DD), (0x09DF,0x09E1),
   (0x09F0,0x09F1), (0x0A05,0x0A0A), (0x0A0F,0x0A10), (0x0A13,0x0A28), (0x0A2A,0x0A30), (0x0A32,0x0A33),
   (0x0A35,0x0A36), (0x0A38,0x0A39), (0x0A59,0x0A5C), (0x0A5E,0x0A5E), (0x0A72,0x0A74), (0x0A85,0x0A8B),
   (0x0A8D,0x0A8D), (0x0A8F,0x0A91), (0x0A93,0x0AA8), (0x0AAA,0x0AB0), (0x0AB2,0x0AB3), (0x0AB5,0x0AB9),
   (0x0ABD,0x0ABD), (0x0AE0,0x0AE0), (0x0B05,0x0B0C), (0x0B0F,0x0B10), (0x0B13,0x0B28), (0x0B2A,0x0B30),
   (0x0B32,0x0B33), (0x0B36,0x0B39), (0x0B3D,0x0B3D), (0x0B5C,0x0B5D), (0x0B5F,0x0B61), (0x0B85,0x0B8A),
   (0x0B8E,0x0B90), (0x0B92,0x0B95), (0x0B99,0x0B9A), (0x0B9C,0x0B9C), (0x0B9E,0x0B9F), (0x0BA3,0x0BA4),
   (0x0BA8,0x0BAA), (0x0BAE,0x0BB5), (0x0BB7,0x0BB9), (0x0C05,0x0C0C), (0x0C0E,0x0C10), (0x0C12,0x0C28),
   (0x0C2A,0x0C33), (0x0C35,0x0C39), (0x0C60,0x0C61), (0x0C85,0x0C8C), (0x0C8E,0x0C90), (0x0C92,0x0CA8),
   (0x0CAA,0x0CB3), (0x0CB5,0x0CB9), (0x0CDE,0x0CDE), (0x0CE0,0x0CE1), (0x0D05,0x0D0C), (0x0D0E,0x0D10),
   (0x0D12,0x0D28), (0x0D2A,0x0D39), (0x0D60,0x0D61), (0x0E01,0x0E2E), (0x0E30,0x0E30), (0x0E32,0x0E33),
   (0x0E40,0x0E45), (0x0E81,0x0E82), (0x0E84,0x0E84), (0x0E87,0x0E88), (0x0E8A,0x0E8A), (0x0E8D,0x0E8D),
   (0x0E94,0x0E97), (0x0E99,0x0E9F), (0x0EA1,0x0EA3), (0x0EA5,0x0EA5), (0x0EA7,0x0EA7), (0x0EAA,0x0EAB),
   (0x0EAD,0x0EAE), (0x0EB0,0x0EB0), (0x0EB2,0x0EB3), (0x0EBD,0x0EBD), (0x0EC0,0x0EC4), (0x0F40,0x0F47),
   (0x0F49,0x0F69), (0x10A0,0x10C5), (0x10D0,0x10F6), (0x1100,0x1100), (0x1102,0x1103), (0x1105,0x1107),
   (0x1109,0x1109), (0x110B,0x110C), (0x110E,0x1112), (0x113C,0x113C), (0x113E,0x113E), (0x1140,0x1140),
   (0x114C,0x114C), (0x114E,0x114E), (0x1150,0x1150), (0x1154,0x1155), (0x1159,0x1159), (0x115F,0x1161),
   (0x1163,0x1163), (0x1165,0x1165), (0x1167,0x1167), (0x1169,0x1169), (0x116D,0x116E), (0x1172,0x1173),
   (0x1175,0x1175), (0x119E,0x119E), (0x11A8,0x11A8), (0x11AB,0x11AB), (0x11AE,0x11AF), (0x11B7,0x11B8),
   (0x11BA,0x11BA), (0x11BC,0x11C2), (0x11EB,0x11EB), (0x11F0,0x11F0), (0x11F9,0x11F9), (0x1E00,0x1E9B),
   (0x1EA0,0x1EF9), (0x1F00,0x1F15), (0x1F18,0x1F1D), (0x1F20,0x1F45), (0x1F48,0x1F4D), (0x1F50,0x1F57),
   (0x1F59,0x1F59), (0x1F5B,0x1F5B), (0x1F5D,0x1F5D), (0x1F5F,0x1F7D), (0x1F80,0x1FB4), (0x1FB6,0x1FBC),
   (0x1FBE,0x1FBE), (0x1FC2,0x1FC4), (0x1FC6,0x1FCC), (0x1FD0,0x1FD3), (0x1FD6,0x1FDB), (0x1FE0,0x1FEC),
   (0x1FF2,0x1FF4), (0x1FF6,0x1FFC), (0x2126,0x2126), (0x212A,0x212B), (0x212E,0x212E), (0x2180,0x2182),
   (0x3007,0x3007), (0x3021,0x3029), (0x3041,0x3094), (0x30A1,0x30FA), (0x3105,0x312C), (0x4E00,0x9FA5),
   (0xAC00,0xD7A3),
];

#[rustfmt::skip]
const NAME_CHAR_RANGES: &[(u32, u32)] = &[
   (0x002D,0x002E), (0x0030,0x003A), (0x0041,0x005A), (0x005F,0x005F), (0x0061,0x007A), (0x00B7,0x00B7),
   (0x00C0,0x00D6), (0x00D8,0x00F6), (0x00F8,0x0131), (0x0134,0x013E), (0x0141,0x0148), (0x014A,0x017E),
   (0x0180,0x01C3), (0x01CD,0x01F0), (0x01F4,0x01F5), (0x01FA,0x0217), (0x0250,0x02A8), (0x02BB,0x02C1),
   (0x02D0,0x02D1), (0x0300,0x0345), (0x0360,0x0361), (0x0386,0x038A), (0x038C,0x038C), (0x038E,0x03A1),
   (0x03A3,0x03CE), (0x03D0,0x03D6), (0x03DA,0x03DA), (0x03DC,0x03DC), (0x03DE,0x03DE), (0x03E0,0x03E0),
   (0x03E2,0x03F3), (0x0401,0x040C), (0x040E,0x044F), (0x0451,0x045C), (0x045E,0x0481), (0x0483,0x0486),
   (0x0490,0x04C4), (0x04C7,0x04C8), (0x04CB,0x04CC), (0x04D0,0x04EB), (0x04EE,0x04F5), (0x04F8,0x04F9),
   (0x0531,0x0556), (0x0559,0x0559), (0x0561,0x0586), (0x0591,0x05A1), (0x05A3,0x05B9), (0x05BB,0x05BD),
   (0x05BF,0x05BF), (0x05C1,0x05C2), (0x05C4,0x05C4), (0x05D0,0x05EA), (0x05F0,0x05F2), (0x0621,0x063A),
   (0x0640,0x0652), (0x0660,0x0669), (0x0670,0x06B7), (0x06BA,0x06BE), (0x06C0,0x06CE), (0x06D0,0x06D3),
   (0x06D5,0x06E8), (0x06EA,0x06ED), (0x06F0,0x06F9), (0x0901,0x0903), (0x0905,0x0939), (0x093C,0x094D),
   (0x0951,0x0954), (0x0958,0x0963), (0x0966,0x096F), (0x0981,0x0983), (0x0985,0x098C), (0x098F,0x0990),
   (0x0993,0x09A8), (0x09AA,0x09B0), (0x09B2,0x09B2), (0x09B6,0x09B9), (0x09BC,0x09BC), (0x09BE,0x09C4),
   (0x09C7,0x09C8), (0x09CB,0x09CD), (0x09D7,0x09D7), (0x09DC,0x09DD), (0x09DF,0x09E3), (0x09E6,0x09F1),
   (0x0A02,0x0A02), (0x0A05,0x0A0A), (0x0A0F,0x0A10), (0x0A13,0x0A28), (0x0A2A,0x0A30), (0x0A32,0x0A33),
   (0x0A35,0x0A36), (0x0A38,0x0A39), (0x0A3C,0x0A3C), (0x0A3E,0x0A42), (0x0A47,0x0A48), (0x0A4B,0x0A4D),
   (0x0A59,0x0A5C), (0x0A5E,0x0A5E), (0x0A66,0x0A74), (0x0A81,0x0A83), (0x0A85,0x0A8B), (0x0A8D,0x0A8D),
   (0x0A8F,0x0A91), (0x0A93,0x0AA8), (0x0AAA,0x0AB0), (0x0AB2,0x0AB3), (0x0AB5,0x0AB9), (0x0ABC,0x0AC5),
   (0x0AC7,0x0AC9), (0x0ACB,0x0ACD), (0x0AE0,0x0AE0), (0x0AE6,0x0AEF), (0x0B01,0x0B03), (0x0B05,0x0B0C),
   (0x0B0F,0x0B10), (0x0B13,0x0B28), (0x0B2A,0x0B30), (0x0B32,0x0B33), (0x0B36,0x0B39), (0x0B3C,0x0B43),
   (0x0B47,0x0B48), (0x0B4B,0x0B4D), (0x0B56,0x0B57), (0x0B5C,0x0B5D), (0x0B5F,0x0B61), (0x0B66,0x0B6F),
   (0x0B82,0x0B83), (0x0B85,0x0B8A), (0x0B8E,0x0B90), (0x0B92,0x0B95), (0x0B99,0x0B9A), (0x0B9C,0x0B9C),
   (0x0B9E,0x0B9F), (0x0BA3,0x0BA4), (0x0BA8,0x0BAA), (0x0BAE,0x0BB5), (0x0BB7,0x0BB9), (0x0BBE,0x0BC2),
   (0x0BC6,0x0BC8), (0x0BCA,0x0BCD), (0x0BD7,0x0BD7), (0x0BE7,0x0BEF), (0x0C01,0x0C03), (0x0C05,0x0C0C),
   (0x0C0E,0x0C10), (0x0C12,0x0C28), (0x0C2A,0x0C33), (0x0C35,0x0C39), (0x0C3E,0x0C44), (0x0C46,0x0C48),
   (0x0C4A,0x0C4D), (0x0C55,0x0C56), (0x0C60,0x0C61), (0x0C66,0x0C6F), (0x0C82,0x0C83), (0x0C85,0x0C8C),
   (0x0C8E,0x0C90), (0x0C92,0x0CA8), (0x0CAA,0x0CB3), (0x0CB5,0x0CB9), (0x0CBE,0x0CC4), (0x0CC6,0x0CC8),
   (0x0CCA,0x0CCD), (0x0CD5,0x0CD6), (0x0CDE,0x0CDE), (0x0CE0,0x0CE1), (0x0CE6,0x0CEF), (0x0D02,0x0D03),
   (0x0D05,0x0D0C), (0x0D0E,0x0D10), (0x0D12,0x0D28), (0x0D2A,0x0D39), (0x0D3E,0x0D43), (0x0D46,0x0D48),
   (0x0D4A,0x0D4D), (0x0D57,0x0D57), (0x0D60,0x0D61), (0x0D66,0x0D6F), (0x0E01,0x0E2E), (0x0E30,0x0E3A),
   (0x0E40,0x0E4E), (0x0E50,0x0E59), (0x0E81,0x0E82), (0x0E84,0x0E84), (0x0E87,0x0E88), (0x0E8A,0x0E8A),
   (0x0E8D,0x0E8D), (0x0E94,0x0E97), (0x0E99,0x0E9F), (0x0EA1,0x0EA3), (0x0EA5,0x0EA5), (0x0EA7,0x0EA7),
   (0x0EAA,0x0EAB), (0x0EAD,0x0EAE), (0x0EB0,0x0EB9), (0x0EBB,0x0EBD), (0x0EC0,0x0EC4), (0x0EC6,0x0EC6),
   (0x0EC8,0x0ECD), (0x0ED0,0x0ED9), (0x0F18,0x0F19), (0x0F20,0x0F29), (0x0F35,0x0F35), (0x0F37,0x0F37),
   (0x0F39,0x0F39), (0x0F3E,0x0F47), (0x0F49,0x0F69), (0x0F71,0x0F84), (0x0F86,0x0F8B), (0x0F90,0x0F95),
   (0x0F97,0x0F97), (0x0F99,0x0FAD), (0x0FB1,0x0FB7), (0x0FB9,0x0FB9), (0x10A0,0x10C5), (0x10D0,0x10F6),
   (0x1100,0x1100), (0x1102,0x1103), (0x1105,0x1107), (0x1109,0x1109), (0x110B,0x110C), (0x110E,0x1112),
   (0x113C,0x113C), (0x113E,0x113E), (0x1140,0x1140), (0x114C,0x114C), (0x114E,0x114E), (0x1150,0x1150),
   (0x1154,0x1155), (0x1159,0x1159), (0x115F,0x1161), (0x1163,0x1163), (0x1165,0x1165), (0x1167,0x1167),
   (0x1169,0x1169), (0x116D,0x116E), (0x1172,0x1173), (0x1175,0x1175), (0x119E,0x119E), (0x11A8,0x11A8),
   (0x11AB,0x11AB), (0x11AE,0x11AF), (0x11B7,0x11B8), (0x11BA,0x11BA), (0x11BC,0x11C2), (0x11EB,0x11EB),
   (0x11F0,0x11F0), (0x11F9,0x11F9), (0x1E00,0x1E9B), (0x1EA0,0x1EF9), (0x1F00,0x1F15), (0x1F18,0x1F1D),
   (0x1F20,0x1F45), (0x1F48,0x1F4D), (0x1F50,0x1F57), (0x1F59,0x1F59), (0x1F5B,0x1F5B), (0x1F5D,0x1F5D),
   (0x1F5F,0x1F7D), (0x1F80,0x1FB4), (0x1FB6,0x1FBC), (0x1FBE,0x1FBE), (0x1FC2,0x1FC4), (0x1FC6,0x1FCC),
   (0x1FD0,0x1FD3), (0x1FD6,0x1FDB), (0x1FE0,0x1FEC), (0x1FF2,0x1FF4), (0x1FF6,0x1FFC), (0x20D0,0x20DC),
   (0x20E1,0x20E1), (0x2126,0x2126), (0x212A,0x212B), (0x212E,0x212E), (0x2180,0x2182), (0x3005,0x3005),
   (0x3007,0x3007), (0x3021,0x302F), (0x3031,0x3035), (0x3041,0x3094), (0x3099,0x309A), (0x309D,0x309E),
   (0x30A1,0x30FA), (0x30FC,0x30FE), (0x3105,0x312C), (0x4E00,0x9FA5), (0xAC00,0xD7A3),
];

fn in_name_ranges(ranges: &[(u32, u32)], ch: char) -> bool {
    let unit = ch as u32;
    ranges
        .binary_search_by(|&(lo, hi)| {
            // `binary_search_by` compares the element against the key: a
            // range wholly below the unit orders Greater, one wholly above
            // orders Less.
            if unit < lo {
                std::cmp::Ordering::Greater
            } else if unit > hi {
                std::cmp::Ordering::Less
            } else {
                std::cmp::Ordering::Equal
            }
        })
        .is_ok()
}

/// The first character of a name.
fn is_name_start(ch: char) -> bool {
    in_name_ranges(NAME_START_RANGES, ch)
}

/// A character after the first of a name. The table carries the colon
/// inside 0x0030–0x003A; [`reference_name`] refuses it for entity
/// reference names on top of this.
fn is_name_char(ch: char) -> bool {
    in_name_ranges(NAME_CHAR_RANGES, ch)
}

fn is_xml_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\r' | b'\n')
}

/// The characters XML 1.0 allows: tab, line feed, carriage return, and the
/// ranges that exclude the controls, the surrogates and the non-characters.
fn is_xml_char(ch: char) -> bool {
    matches!(
        ch,
        '\t' | '\n' | '\r' | '\u{20}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}'
            | '\u{10000}'..='\u{10FFFF}'
    )
}

/// One run of character data, up to the next `<` or the end of the document.
/// Character data may not contain `]]>`, a bare `&`, a reference to an
/// undeclared entity, a NUL or any character XML does not allow; the pin's
/// reader refuses each (probes: stray-close-brackets, bare-amp,
/// undefined-entity-text, nul-in-text, control-byte). The run's text is not
/// read: Nini ignores character data (probe: text-nodes).
fn scan_text(text: &str, from: usize, ctx: &mut Ctx<'_>) -> Option<usize> {
    let mut index = from;
    while index < text.len() {
        let ch = text[index..].chars().next()?;
        let width = ch.len_utf8();
        if ch == '<' {
            break;
        }
        if !is_xml_char(ch) {
            return None;
        }
        if ch == ']' && text[index..].starts_with("]]>") {
            return None;
        }
        if ch == '&' {
            index = scan_reference(text, index, ctx, false, 0, false)?.0;
            continue;
        }
        index += width;
    }
    Some(index)
}

/// One `&...;` reference at `from`, with the text it contributes and the
/// index past it. A predefined entity contributes its character; a numeric
/// reference contributes its scalar (probes: numref-attr, numref-zero).
/// The pin's reader contributes the code unit itself where XML does not
/// allow one — a lone surrogate arrives as the surrogate, an over-range
/// reference as two U+DC00 units (probe: numref-codes; the round-1 rounds
/// printed these lossily, and the console's U+FFFD is not the reader's
/// value). A Rust `String` cannot carry a lone surrogate, so Ferroan
/// contributes U+FFFD in its place — a forced divergence recorded in
/// docs/found/Q400.md; the adjacent high/low pair the pin carries as one
/// scalar outside the BMP is the open half of that divergence. A declared
/// internal entity
/// contributes its value with the value's own references resolved at the
/// use, not at the declaration, so a forward reference and a chain below
/// the depth bound load (probes: dtd-chain-10, fix2-entity-literal). An
/// external entity cannot appear in an attribute value and contributes
/// nothing in character data (probes: fix2-entity-external,
/// dtd-external-text, dtd-entity-external-text-nested). Any other name is
/// an undeclared entity, which the pin's reader refuses
/// (undefined-entity-attr, undefined-entity-text, fix2-entity-param), and a
/// reference that does not end at `;` is not a reference at all (bare-amp).
///
/// `depth` is the nesting level of the value being expanded (0 at the
/// document). `spend_chars` takes the characters a flat reference
/// contributes from the expansion allowance; inside an entity value it is
/// on, at the document it is off, because the document's own characters are
/// not expansion.
fn scan_reference(
    text: &str,
    from: usize,
    ctx: &mut Ctx<'_>,
    in_attr: bool,
    depth: usize,
    spend_chars: bool,
) -> Option<(usize, String)> {
    debug_assert_eq!(text.as_bytes()[from], b'&');
    let rest = &text[from + 1..];
    let mut offset = from + 1;
    if let Some(digit_part) = rest.strip_prefix('#') {
        offset += 1;
        let (radix, digits) = if digit_part.starts_with('x') || digit_part.starts_with('X') {
            offset += 1;
            (16, &digit_part[1..])
        } else {
            (10, digit_part)
        };
        let semicolon = digits.find(';')?;
        let body = &digits[..semicolon];
        if body.is_empty()
            || !body.bytes().all(|byte| {
                if radix == 16 {
                    byte.is_ascii_hexdigit()
                } else {
                    byte.is_ascii_digit()
                }
            })
        {
            return None;
        }
        let scalar = u32::from_str_radix(body, radix)
            .ok()
            .and_then(char::from_u32);
        if spend_chars && !spend(ctx, 1) {
            return None;
        }
        return Some((
            offset + semicolon + 1,
            scalar.unwrap_or('\u{FFFD}').to_string(),
        ));
    }
    let semicolon = rest.find(';')?;
    let name = &rest[..semicolon];
    if !reference_name(name) {
        return None;
    }
    let decoded = match name {
        "amp" => "&",
        "lt" => "<",
        "gt" => ">",
        "quot" => "\"",
        "apos" => "'",
        _ => {
            if let Some(value) = ctx.entities.internal.get(name).copied() {
                let expanded = expand_value(ctx, value, depth, in_attr)?;
                return Some((offset + semicolon + 1, expanded));
            }
            if ctx.entities.external.contains(name) {
                if in_attr {
                    // "An external entity cannot appear in the attribute
                    // value" (probe: fix2-entity-external).
                    return None;
                }
                // In character data the pin's reader contributes nothing
                // (probe: dtd-external-text); Nini ignores the text either
                // way.
                return Some((offset + semicolon + 1, String::new()));
            }
            return None;
        }
    };
    if spend_chars && !spend(ctx, 1) {
        return None;
    }
    Some((offset + semicolon + 1, decoded.to_owned()))
}

/// A named reference's name: a name-start character and name characters.
/// A colon is refused in a reference whether or not the subset declared it
/// (probes: colon-ref-undeclared-attr, colon-ref-declared-attr-simple,
/// colon-ref-declared-text) — the pin's name table carries a colon as a
/// name character, so the reference grammar refuses it here on top of the
/// table — and neither is a leading digit (probe: dtd-entity-digit-name-ref).
fn reference_name(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) if is_name_start(first) => {}
        _ => return false,
    }
    chars.all(|ch| is_name_char(ch) && ch != ':')
}

/// The text an entity's value contributes with the value's own references
/// resolved, at nesting level `depth`. Every character the value
/// contributes counts against the expansion allowance, and a level past
/// [`MAX_ENTITY_DEPTH`] refuses the file: the pin has neither bound — a
/// cycle never ends and a wide expansion loads (probes: dtd-chain-1000 and
/// the 2 MB expansion) — so Ferroan bounds the work.
fn expand_value(ctx: &mut Ctx<'_>, value: &str, depth: usize, in_attr: bool) -> Option<String> {
    if depth > MAX_ENTITY_DEPTH {
        limit_hit(
            ctx,
            LIBRARY_ENTITY_DEPTH,
            MAX_ENTITY_DEPTH as u64,
            depth as u64,
        );
        return None;
    }
    let mut out = String::new();
    let mut index = 0;
    while index < value.len() {
        let ch = value[index..].chars().next()?;
        if ch == '&' {
            // A nested entity's expansion spends its own characters as it
            // produces them; the flat references spend here.
            let (end, decoded) = scan_reference(value, index, ctx, in_attr, depth + 1, true)?;
            out.push_str(&decoded);
            index = end;
            continue;
        }
        if !spend(ctx, 1) {
            return None;
        }
        out.push(ch);
        index += ch.len_utf8();
    }
    Some(out)
}

/// One quoted attribute value, character references decoded. The literal
/// characters are kept as written: the pin's reader does not fold a literal
/// tab or line break into a space (probes: norm literal-tab, norm literal-lf,
/// norm numref-tab). A `<`, a NUL, a character XML does not allow or an
/// unterminated value is refused (probes: lt-in-attr, nul-in-text); a `>`
/// inside the quotes is an ordinary character (probe: gt-in-attr).
fn scan_attr_value(text: &str, quote: char, ctx: &mut Ctx<'_>) -> Option<(usize, String)> {
    let mut out = String::new();
    let mut index = 0;
    while index < text.len() {
        let ch = text[index..].chars().next()?;
        let width = ch.len_utf8();
        if ch == quote {
            return Some((index + width, out));
        }
        if ch == '<' || !is_xml_char(ch) {
            return None;
        }
        if ch == '&' {
            let (end, decoded) = scan_reference(text, index, ctx, true, 0, false)?;
            out.push_str(&decoded);
            index = end;
            continue;
        }
        out.push(ch);
        index += width;
    }
    None
}

/// A comment. Its body may not contain `--` and may not end in `-`; the
/// pin's reader refuses both (probe: comment-double-dash), and a `--` that
/// straddles the body's last character and the close is how an ending `-`
/// shows in the bytes, so the search runs one byte past the body. The
/// returned index is the whole comment's length, `<!--` included.
fn scan_comment(text: &str) -> Option<usize> {
    let rest = &text[4..];
    let end = rest.find("-->")?;
    if rest[..end + 1].contains("--") {
        return None;
    }
    Some(end + 7)
}

/// A processing-instruction target. `<??>` and `<? ?>` have no target and
/// the pin's reader refuses them (probes: pi-empty, pi-space).
fn scan_pi_target(text: &str) -> Option<(&str, usize)> {
    let rest = &text[2..];
    let (name, end) = scan_name(rest)?;
    Some((name, end))
}

/// The XML declaration, which must be the first node. The `version` is
/// required and must be 1.0; `standalone` is yes or no; `encoding` is not
/// checked here because the decoder above already checked the name against
/// the encodings .NET carries. Any other pseudo-attribute, a repeated one, or
/// an unquoted value is refused, as the pin's reader refuses them (probes:
/// decl-no-version, decl-version-11, version-2, decl-unknown-attr,
/// decl-standalone-maybe, decl-standalone).
fn scan_declaration(text: &str, ctx: &mut Ctx<'_>) -> Option<usize> {
    debug_assert!(text.starts_with("<?xml"));
    let end = text.find("?>")?;
    let inner = &text[5..end];
    let mut index = 0;
    let mut saw_version = false;
    let mut saw_encoding = false;
    let mut standalone: Option<String> = None;
    loop {
        while index < inner.len() && is_xml_space(inner.as_bytes()[index]) {
            index += 1;
        }
        if index >= inner.len() {
            break;
        }
        let (name, next) = scan_name(&inner[index..])?;
        index += next;
        while index < inner.len() && is_xml_space(inner.as_bytes()[index]) {
            index += 1;
        }
        if inner.as_bytes().get(index) != Some(&b'=') {
            return None;
        }
        index += 1;
        while index < inner.len() && is_xml_space(inner.as_bytes()[index]) {
            index += 1;
        }
        let quote = *inner.as_bytes().get(index)?;
        if quote != b'"' && quote != b'\'' {
            return None;
        }
        index += 1;
        let (value_end, value) = scan_attr_value(&inner[index..], char::from(quote), ctx)?;
        index += value_end;
        match name {
            "version" => {
                if saw_version || value != "1.0" {
                    return None;
                }
                saw_version = true;
            }
            "encoding" => {
                if saw_encoding {
                    return None;
                }
                saw_encoding = true;
            }
            "standalone" => {
                if standalone.is_some() {
                    return None;
                }
                standalone = Some(value);
            }
            _ => return None,
        }
    }
    if !saw_version {
        return None;
    }
    if standalone.is_some_and(|value| value != "yes" && value != "no") {
        return None;
    }
    Some(end + 2)
}

/// An end tag. It carries no attributes and no slash: the pin's reader
/// refuses both (probe: endtag-with-attr). The returned index is past the
/// tag's `>`, relative to the start of `</`.
fn scan_end_tag(text: &str) -> Option<(&str, usize)> {
    let rest = &text[2..];
    let (name, mut index) = scan_name(rest)?;
    while index < rest.len() && is_xml_space(rest.as_bytes()[index]) {
        index += 1;
    }
    if rest.as_bytes().get(index) != Some(&b'>') {
        return None;
    }
    Some((name, index + 3))
}

/// A document type declaration, only before the root and at most once (the
/// caller tracks the second; probe: fix1-two-doctype). The name is required
/// (probe: doctype-no-name). After it the pin's reader accepts an external
/// identifier — which it never reads (probes: dtd-external-system,
/// dtd-external-public) — an internal subset, or nothing; the legacy
/// `<!DOCTYPE name "file">` form is not accepted (probe:
/// dtd-external-legacy). The returned index is the whole declaration's
/// length, `<!DOCTYPE` included.
fn scan_doctype<'a>(text: &'a str, ctx: &mut Ctx<'a>) -> Option<usize> {
    debug_assert!(text.starts_with("<!DOCTYPE"));
    let rest = &text[9..];
    let mut index = skip_space(rest, 0);
    let (_, next) = scan_name(&rest[index..])?;
    index += next;
    loop {
        index = skip_space(rest, index);
        let byte = *rest.as_bytes().get(index)?;
        if byte == b'>' {
            return Some(index + 10);
        }
        if byte == b'[' {
            index = scan_subset(rest, index + 1, ctx)?;
            index = skip_space(rest, index);
            if *rest.as_bytes().get(index)? != b'>' {
                return None;
            }
            return Some(index + 10);
        }
        // An external identifier: SYSTEM with one quoted id, PUBLIC with a
        // public and a system id. The pin never reads the file.
        let (keyword, next) = scan_name(&rest[index..])?;
        if keyword != "SYSTEM" && keyword != "PUBLIC" {
            return None;
        }
        index += next;
        index = skip_space(rest, index);
        index = skip_quoted(rest, index)?;
        if keyword == "PUBLIC" {
            index = skip_space(rest, index);
            index = skip_quoted(rest, index)?;
        }
    }
}

/// The internal subset from just past its `[`: comments and declarations,
/// and nothing else, up to and including the closing `]`. Junk, a `%`
/// reference and a conditional section are refused — "Expected DTD markup
/// was not found" and "A conditional section is not allowed in an internal
/// subset" (probes: dtd-junk, dtd-param-ref, dtd-conditional). The returned
/// index is past the `]`.
fn scan_subset<'a>(text: &'a str, mut index: usize, ctx: &mut Ctx<'a>) -> Option<usize> {
    loop {
        index = skip_space(text, index);
        if text[index..].starts_with("<!--") {
            index += scan_comment(&text[index..])?;
            continue;
        }
        if text[index..].starts_with("<!") {
            index += scan_subset_declaration(&text[index..], ctx)?;
            continue;
        }
        if text.as_bytes().get(index) == Some(&b']') {
            return Some(index + 1);
        }
        return None;
    }
}

/// One declaration inside the subset, from its `<!`. The pin's reader takes
/// the four declaration keywords, in its own case, and refuses anything
/// else — "Expected DTD markup was not found" (probes: dtd-unknown-kw,
/// dtd-entity-lower, dtd-element-lower). `ENTITY` is stored; the others are
/// checked for a declared name the pin's table allows and skipped to their
/// close (probes: dtd-attlist-ok, dtd-element-ok, dtd-element-times,
/// dtd-notation-times). A conditional section starts with `<![`, whose `[`
/// is no name character, and is refused.
fn scan_subset_declaration<'a>(text: &'a str, ctx: &mut Ctx<'a>) -> Option<usize> {
    debug_assert!(text.starts_with("<!"));
    let (keyword, mut index) = scan_name(&text[2..])?;
    index += 2;
    if !matches!(keyword, "ENTITY" | "ELEMENT" | "ATTLIST" | "NOTATION") {
        return None;
    }
    index = skip_space(text, index);
    if keyword == "ENTITY" {
        return scan_entity_declaration(text, index, ctx);
    }
    let (_, next) = scan_name(&text[index..])?;
    index += next;
    skip_to_close(text, index)
}

/// One `ENTITY` declaration from just past the keyword. A general internal
/// entity is stored with its raw value, whose references are validated
/// here and resolved at use (probes: fix2-entity-literal, dtd-chain-10);
/// the first declaration of a name wins and a repeat is still validated
/// (probe: fix2-entity-redef). A parameter entity is not a general entity
/// and is skipped (probe: fix2-entity-param). An external entity is
/// recorded by name and never read (probes: fix2-entity-external,
/// dtd-external-text); its identifier must be quoted (probes:
/// dtd-entity-system-unquoted, dtd-entity-public-one-id). An unquoted value
/// is refused (probe: dtd-entity-unquoted).
fn scan_entity_declaration<'a>(
    text: &'a str,
    mut index: usize,
    ctx: &mut Ctx<'a>,
) -> Option<usize> {
    if text.as_bytes().get(index) == Some(&b'%') {
        index += 1;
        index = skip_space(text, index);
        let (_, next) = scan_name(&text[index..])?;
        index += next;
        return skip_to_close(text, index);
    }
    let (name, next) = scan_name(&text[index..])?;
    index += next;
    index = skip_space(text, index);
    let byte = *text.as_bytes().get(index)?;
    if byte == b'"' || byte == b'\'' {
        let (value, end) = scan_entity_value(text, index)?;
        index = skip_space(text, end);
        store_entity(ctx, name, Some(value))?;
        if *text.as_bytes().get(index)? != b'>' {
            return None;
        }
        return Some(index + 1);
    }
    let (keyword, next) = scan_name(&text[index..])?;
    if keyword != "SYSTEM" && keyword != "PUBLIC" {
        return None;
    }
    index += next;
    index = skip_space(text, index);
    index = skip_quoted(text, index)?;
    if keyword == "PUBLIC" {
        index = skip_space(text, index);
        index = skip_quoted(text, index)?;
    }
    index = skip_space(text, index);
    store_entity(ctx, name, None)?;
    if *text.as_bytes().get(index)? != b'>' {
        return None;
    }
    Some(index + 1)
}

/// One quoted entity value, with the index past its close quote. The value
/// keeps its references for the use below to resolve; its literals may not
/// carry `<`, a character XML does not allow, or a reference the pin's
/// parser would not read — a bare `&`, a name with a colon or a leading
/// digit, an unclosed `;` (probes: dtd-lt-value, dtd-bare-amp-value,
/// dtd-entity-control-value, colon-ref-*, dtd-entity-digit-name-ref). A `>`
/// inside the value is an ordinary character (probe: dtd-entity-value-gt),
/// and so is the other quote character (probe: dtd-entity-nested-quote).
fn scan_entity_value(text: &str, from: usize) -> Option<(&str, usize)> {
    let quote = text.as_bytes()[from];
    let quote_char = char::from(quote);
    let start = from + 1;
    let mut index = start;
    while index < text.len() {
        let ch = text[index..].chars().next()?;
        if ch == quote_char {
            return Some((&text[start..index], index + ch.len_utf8()));
        }
        if ch == '<' || !is_xml_char(ch) {
            return None;
        }
        if ch == '&' {
            index += scan_reference_syntax(&text[index..])?;
            continue;
        }
        index += ch.len_utf8();
    }
    None
}

/// The length of one reference's syntax at the start of `text`, without
/// resolving it: the form the pin's parser reads. A named reference carries
/// no colon and does not start with a digit (probes: colon-ref-*,
/// dtd-entity-digit-name-ref); a numeric reference is digits, or `x` hex
/// (probe: dtd-numeric-ref-in-value).
fn scan_reference_syntax(text: &str) -> Option<usize> {
    debug_assert!(text.starts_with('&'));
    let rest = &text[1..];
    let mut offset = 1;
    if let Some(digit_part) = rest.strip_prefix('#') {
        offset += 1;
        let (radix, digits) = if digit_part.starts_with('x') || digit_part.starts_with('X') {
            offset += 1;
            (16, &digit_part[1..])
        } else {
            (10, digit_part)
        };
        let semicolon = digits.find(';')?;
        let body = &digits[..semicolon];
        if body.is_empty()
            || !body.bytes().all(|byte| {
                if radix == 16 {
                    byte.is_ascii_hexdigit()
                } else {
                    byte.is_ascii_digit()
                }
            })
        {
            return None;
        }
        return Some(offset + semicolon + 1);
    }
    let semicolon = rest.find(';')?;
    if !reference_name(&rest[..semicolon]) {
        return None;
    }
    Some(offset + semicolon + 1)
}

fn skip_space(text: &str, mut index: usize) -> usize {
    while index < text.len() && is_xml_space(text.as_bytes()[index]) {
        index += 1;
    }
    index
}

/// A quoted identifier, with the index past its close quote.
fn skip_quoted(text: &str, mut index: usize) -> Option<usize> {
    let quote = *text.as_bytes().get(index)?;
    if quote != b'"' && quote != b'\'' {
        return None;
    }
    index += 1;
    while index < text.len() {
        if text.as_bytes()[index] == quote {
            return Some(index + 1);
        }
        index += 1;
    }
    None
}

/// The index past the `>` that closes a declaration, quoted strings intact.
fn skip_to_close(text: &str, mut index: usize) -> Option<usize> {
    let mut quote: Option<u8> = None;
    while index < text.len() {
        let byte = text.as_bytes()[index];
        if let Some(open) = quote {
            if byte == open {
                quote = None;
            }
        } else if byte == b'"' || byte == b'\'' {
            quote = Some(byte);
        } else if byte == b'>' {
            return Some(index + 1);
        }
        index += 1;
    }
    None
}

fn text_value(value: Option<&String>, default: &str) -> String {
    value.cloned().unwrap_or_else(|| default.to_owned())
}

fn short_value(value: Option<&String>, default: i32) -> i32 {
    i32::from(int_value(value, default) as i16)
}

fn ushort_value(value: Option<&String>, default: i32) -> i32 {
    i32::from(int_value(value, default) as u16)
}

fn int_value(value: Option<&String>, default: i32) -> i32 {
    value
        .and_then(|text| text.trim().parse().ok())
        .unwrap_or(default)
}

fn long_value(value: Option<&String>, default: u32) -> u32 {
    value
        .and_then(|text| text.trim().parse::<i64>().ok())
        .map(|number| number as u32)
        .unwrap_or(default)
}

fn unix_now() -> i32 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|duration| i32::try_from(duration.as_secs()).ok())
        .unwrap_or(0)
}

fn uuid_value(value: Option<&String>, default: &str) -> Uuid {
    value
        .and_then(|text| Uuid::parse_str(text.trim()).ok())
        .or_else(|| Uuid::parse_str(default).ok())
        .unwrap_or(Uuid::nil())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn root_version_and_group_permissions_follow_the_nini_quirk() {
        let dir = ferroan_testkit::TempDir::new("ferroan-library");
        fs::write(
            dir.path().join("Libraries.xml"),
            r#"<Nini>
  <Section Name="OpenSim Standard Library">
    <Key Name="RootVersion" Value="429"/>
  </Section>
  <!-- <Section Name="Ignored"><Key Name="foldersFile" Value="nope.xml"/></Section> -->
  <Section Name="Textures Library">
    <Key Name="foldersFile" Value="folders.xml"/>
    <Key Name="itemsFile" Value="items.xml"/>
  </Section>
</Nini>"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("folders.xml"),
            r#"<Nini><Section Name="Texture Library">
    <Key Name="folderID" Value="00000112-000f-0000-0000-000100bba001"/>
    <Key Name="parentFolderID" Value="00000112-000f-0000-0000-000100bba000"/>
    <Key Name="name" Value="Texture Library"/>
    <Key Name="type" Value="0"/>
  </Section></Nini>"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("items.xml"),
            r#"<Nini>
  <Section Name="plain">
    <Key Name="inventoryID" Value="00000000-0000-2222-4444-100000001000"/>
    <Key Name="assetID" Value="00000000-0000-2222-3333-100000001000"/>
    <Key Name="folderID" Value="00000112-000f-0000-0000-000100bba001"/>
    <Key Name="name" Value="4-tile2"/>
    <Key Name="description" Value="4-tile2 texture"/>
  </Section>
  <Section Name="quirk">
    <Key Name="inventoryID" Value="00000000-0000-2222-4444-100000001001"/>
    <Key Name="folderID" Value="00000112-000f-0000-0000-000100bba001"/>
    <Key Name="name" Value="quirk"/>
    <Key Name="basePermissions" Value="123"/>
  </Section>
</Nini>"#,
        )
        .unwrap();
        let library = Library::open(&dir.path().join("Libraries.xml"), "OpenSim Library").unwrap();
        assert_eq!(library.folder(library.root_id()).unwrap().version, 429);
        let folder = Uuid::parse_str("00000112-000f-0000-0000-000100bba001").unwrap();
        assert_eq!(library.child_folders(library.root_id()).len(), 1);
        assert_eq!(library.child_items(folder).len(), 2);
        let plain = library
            .item(Uuid::parse_str("00000000-0000-2222-4444-100000001000").unwrap())
            .unwrap();
        assert_eq!(plain.base_permissions, BASE_PERMISSIONS);
        assert_eq!(plain.group_permissions, 0);
        assert_eq!(plain.description, "4-tile2 texture");
        let quirk = library
            .item(Uuid::parse_str("00000000-0000-2222-4444-100000001001").unwrap())
            .unwrap();
        assert_eq!(quirk.base_permissions, 123);
        assert_eq!(quirk.group_permissions, 123);
        assert_eq!(quirk.asset_id, quirk.id);
        assert!(quirk.creation_date > 1_700_000_000);
    }

    /// F038: `<N` plus a truncated multi-byte character. The lenient scan
    /// sliced `rest[..9]` inside the character; the strict reader refuses the
    /// file: the bytes are not valid UTF-8, let alone a Nini document.
    #[test]
    fn f038_parse_nini_multibyte() {
        refuses_finding("f038");
    }

    /// F041: random bytes next to a `<`. The lenient `<Key` prefix check
    /// sliced `rest[..4]`, which could end inside a character; the strict
    /// reader refuses the file: the bytes are not valid UTF-8.
    #[test]
    fn f041_parse_nini_random() {
        refuses_finding("f041");
    }

    /// F042: the same class as F041 at the `<Section` prefix, `rest[..8]`.
    #[test]
    fn f042_parse_nini_random() {
        refuses_finding("f042");
    }

    /// F018: the generated harness called the lenient `attr` with an empty
    /// name extracted from this input and the scan never advanced. The strict
    /// reader has no empty name to match and refuses the file: its root
    /// element is not `Nini`.
    #[test]
    fn f018_attr_empty_name() {
        let input = include_bytes!("../tests/findings/f018.bin");
        assert_eq!(
            std::str::from_utf8(input).unwrap(),
            "<Key Name=\"\" Value=\"$\\S\">"
        );
        refuses_finding("f018");
    }

    /// A finding file as the control file: the strict reader refuses the
    /// whole load, and no section of the file is applied.
    fn refuses_finding(name: &str) {
        let dir = temp_dir(name);
        let input: &[u8] = match name {
            "f018" => include_bytes!("../tests/findings/f018.bin"),
            "f038" => include_bytes!("../tests/findings/f038.bin"),
            "f041" => include_bytes!("../tests/findings/f041.bin"),
            "f042" => include_bytes!("../tests/findings/f042.bin"),
            other => panic!("unknown finding: {other}"),
        };
        fs::write(dir.join("Libraries.xml"), input).unwrap();
        assert!(matches!(
            Library::open(&dir.join("Libraries.xml"), "OpenSim Library"),
            Err(LibraryError::Malformed)
        ));
        fs::remove_dir_all(&dir).unwrap();
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ferroan-library-{tag}-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// The document the pinned reader is probed with: one section, one key.
    const PROBE_DOC: &str =
        "<Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"/></Section></Nini>";

    /// The bytes through the loader's own decode and parse steps.
    fn decoded(bytes: &[u8]) -> Result<Vec<HashMap<String, String>>, LibraryError> {
        decode_library_text(bytes).and_then(|text| parse_nini(&text))
    }

    /// `text` in UTF-16, with or without its byte order mark.
    fn utf16(text: &str, little: bool, bom: bool) -> Vec<u8> {
        let mut bytes = Vec::new();
        if bom {
            bytes.extend_from_slice(if little { &[0xFF, 0xFE] } else { &[0xFE, 0xFF] });
        }
        for unit in text.encode_utf16() {
            let pair = if little {
                unit.to_le_bytes()
            } else {
                unit.to_be_bytes()
            };
            bytes.extend_from_slice(&pair);
        }
        bytes
    }

    /// FIX 1 (review case): a control file with a complete section setting
    /// root version 429 but no closing document tag. The pin parses the whole
    /// document before it invokes any section action (LibraryService.cs:250)
    /// and skips the file when the reader throws (:257, probe: missing-close),
    /// so no section is applied: the load itself fails.
    #[test]
    fn a_control_file_without_its_close_tag_applies_nothing() {
        let dir = temp_dir("fix1");
        fs::write(
            dir.join("Libraries.xml"),
            "<Nini>\n  <Section Name=\"OpenSim Standard Library\">\n    <Key Name=\"RootVersion\" Value=\"429\"/>\n  </Section>\n",
        )
        .unwrap();
        assert!(matches!(
            Library::open(&dir.join("Libraries.xml"), "OpenSim Library"),
            Err(LibraryError::Malformed)
        ));
        fs::remove_dir_all(&dir).unwrap();
    }

    /// A refused nested file drops only its own sections: the control file
    /// names it once per file (LibraryService.cs:156-160) and one file's
    /// parse error leaves the files beside it loaded. The skip is reported
    /// through ferroan-diag with the refused file's path, as the pin's log
    /// line names it (LibraryService.cs:257-259).
    #[test]
    fn a_malformed_nested_file_is_skipped_beside_its_siblings() {
        let dir = temp_dir("nested");
        fs::write(
            dir.join("Libraries.xml"),
            "<Nini>\
               <Section Name=\"Textures Library\">\
                 <Key Name=\"foldersFile\" Value=\"folders.xml\"/>\
                 <Key Name=\"itemsFile\" Value=\"items.xml\"/>\
               </Section>\
               <Section Name=\"Broken\">\
                 <Key Name=\"foldersFile\" Value=\"broken.xml\"/>\
               </Section>\
             </Nini>",
        )
        .unwrap();
        fs::write(
            dir.join("folders.xml"),
            "<Nini><Section Name=\"Texture Library\">\
               <Key Name=\"folderID\" Value=\"00000112-000f-0000-0000-000100bba001\"/>\
               <Key Name=\"parentFolderID\" Value=\"00000112-000f-0000-0000-000100bba000\"/>\
               <Key Name=\"name\" Value=\"Texture Library\"/>\
               <Key Name=\"type\" Value=\"0\"/>\
             </Section></Nini>",
        )
        .unwrap();
        fs::write(
            dir.join("items.xml"),
            "<Nini><Section Name=\"plain\">\
               <Key Name=\"inventoryID\" Value=\"00000000-0000-2222-4444-100000001000\"/>\
               <Key Name=\"assetID\" Value=\"00000000-0000-2222-3333-100000001000\"/>\
               <Key Name=\"folderID\" Value=\"00000112-000f-0000-0000-000100bba001\"/>\
               <Key Name=\"name\" Value=\"4-tile2\"/>\
             </Section></Nini>",
        )
        .unwrap();
        fs::write(dir.join("broken.xml"), "<Nini><Section Name=\"x\">").unwrap();
        let library = Library::open(&dir.join("Libraries.xml"), "OpenSim Library").unwrap();
        let folder = Uuid::parse_str("00000112-000f-0000-0000-000100bba001").unwrap();
        assert_eq!(library.child_folders(library.root_id()).len(), 1);
        assert_eq!(library.child_items(folder).len(), 1);
        let item = library
            .item(Uuid::parse_str("00000000-0000-2222-4444-100000001000").unwrap())
            .unwrap();
        assert_eq!(item.name, "4-tile2");
        let readout = ferroan_diag::render();
        assert!(
            readout.contains(&dir.join("broken.xml").display().to_string()),
            "the readout does not name the skipped file: {readout}"
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    /// FIX 2a (review case): `<Keyé` is not `<Key`. The lenient scan
    /// prefix-matched it and overwrote root version 429 with 7; the pin's
    /// reader matches the full element name exactly (probe: key-acute).
    #[test]
    fn a_longer_key_name_does_not_overwrite_the_real_key() {
        let dir = temp_dir("fix2a");
        fs::write(
            dir.join("Libraries.xml"),
            "<Nini>\n  <Section Name=\"S\">\n    <Key Name=\"RootVersion\" Value=\"429\"/>\n    <Keyé Name=\"RootVersion\" Value=\"7\"/>\n  </Section>\n</Nini>\n",
        )
        .unwrap();
        let library = Library::open(&dir.join("Libraries.xml"), "OpenSim Library").unwrap();
        assert_eq!(library.folder(library.root_id()).unwrap().version, 429);
        fs::remove_dir_all(&dir).unwrap();
    }

    /// Elements whose name is not exactly `Section` or `Key` are ignored, but
    /// their contents must still be well-formed: a lower-case `section`, an
    /// upper-case `KEY`, a longer `SectionExtra`, a declared-prefix
    /// `foo:Section`, a `Key` at the root, and a `Key`'s own children (the
    /// key itself still reads) all leave the config untouched (probes:
    /// lower-section, upper-key, section-extra, prefixed-section, key-at-root,
    /// key-with-children).
    #[test]
    fn names_that_are_not_exactly_section_or_key_are_ignored() {
        let doc = "<Nini xmlns:foo=\"http://example.org\">\
                     <section Name=\"lower\"/>\
                     <KEY Name=\"k\" Value=\"v\"/>\
                     <SectionExtra Name=\"x\"/>\
                     <foo:Section Name=\"prefixed\"/>\
                     <Key Name=\"at-root\" Value=\"1\"/>\
                     <Section Name=\"S\">\
                       <Key Name=\"RootVersion\" Value=\"429\">\
                         <nested Name=\"deep\"/>\
                       </Key>\
                       <Key Name=\"itemsFile\" Value=\"items.xml\"/>\
                     </Section>\
                   </Nini>";
        let sections = parse_nini(doc).unwrap();
        assert_eq!(sections.len(), 1);
        assert_eq!(
            sections[0].get("RootVersion").map(String::as_str),
            Some("429")
        );
        assert_eq!(
            sections[0].get("itemsFile").map(String::as_str),
            Some("items.xml")
        );
    }

    /// The two name tables are the pinned reader's table, not a
    /// transcription: `tools/nini-oracle`'s name-table round sweeps
    /// `XmlCharType.IsStartNCNameCharXml4e` / `IsNameCharXml4e` over all
    /// 65536 code units on .NET 10.0.14 and records the ranges in
    /// `fixtures/nini/round.txt`, where the reader itself agreed with the
    /// swept functions at every round-8 boundary point (the round's
    /// `verify` lines, `verify mismatches: 0`).
    #[test]
    fn the_name_tables_match_the_nini_oracle_fixture() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/nini/round.txt");
        let fixture = fs::read_to_string(path).unwrap_or_else(|error| {
            panic!(
                "the nini oracle fixture is missing at {path}: {error}; \
                 run `dotnet run --project tools/nini-oracle -c Release -- fixtures/nini`"
            )
        });
        assert_eq!(
            fixture_table(&fixture, "nametable start:"),
            NAME_START_RANGES,
            "NAME_START_RANGES differs from fixtures/nini/round.txt"
        );
        assert_eq!(
            fixture_table(&fixture, "nametable char:"),
            NAME_CHAR_RANGES,
            "NAME_CHAR_RANGES differs from fixtures/nini/round.txt"
        );
        // The fixture must also carry the reader/function agreement the
        // tables stand on.
        assert!(
            fixture.lines().any(|line| line == "verify mismatches: 0"),
            "the fixture does not record the reader agreement"
        );
    }

    /// One `nametable <kind>: <ranges>` line of the fixture as ranges.
    fn fixture_table(fixture: &str, prefix: &str) -> Vec<(u32, u32)> {
        let line = fixture
            .lines()
            .find(|line| line.starts_with(prefix))
            .unwrap_or_else(|| panic!("the fixture has no {prefix} line"));
        line[prefix.len()..]
            .trim()
            .split(' ')
            .map(|token| {
                let mut parts = token.split('-');
                let lo = u32::from_str_radix(parts.next().unwrap(), 16).unwrap();
                let hi = match parts.next() {
                    Some(high) => u32::from_str_radix(high, 16).unwrap(),
                    None => lo,
                };
                (lo, hi)
            })
            .collect()
    }

    /// A `Section` without `Name`, a `Key` without `Name` or `Value`, and
    /// attribute names in another case throw past the pin's catch (probes:
    /// section-no-name, key-no-name, key-no-value, attr-lower, attr-upper).
    #[test]
    fn missing_or_miscased_required_attributes_are_refused() {
        for doc in [
            "<Nini><Section/></Nini>",
            "<Nini><Section Name=\"S\"><Key Value=\"v\"/></Section></Nini>",
            "<Nini><Section Name=\"S\"><Key Name=\"k\"/></Section></Nini>",
            "<Nini><Section name=\"S\"><Key Name=\"k\" Value=\"v\"/></Section></Nini>",
            "<Nini><Section Name=\"S\"><Key name=\"k\" Value=\"v\"/></Section></Nini>",
            "<Nini><Section Name=\"S\"><Key Name=\"k\" value=\"v\"/></Section></Nini>",
        ] {
            assert!(parse_nini(doc).is_err(), "accepted {doc}");
        }
    }

    /// A section that repeats a key: the pin's dictionary add throws past the
    /// catch (probe: duplicate-keys).
    #[test]
    fn a_repeated_key_is_refused() {
        let doc = "<Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"1\"/><Key Name=\"k\" Value=\"2\"/></Section></Nini>";
        assert!(parse_nini(doc).is_err());
    }

    /// FIX 2b (review case): a BOM-marked UTF-16 control file. The old loader
    /// lossy-decoded UTF-8, found no section and left version 1; the pin's
    /// reader honors the BOM (probes: utf16le-bom, utf16be-bom).
    #[test]
    fn a_utf16_control_file_with_a_bom_loads() {
        for (tag, little) in [("le", true), ("be", false)] {
            let dir = temp_dir(tag);
            fs::write(dir.join("Libraries.xml"), utf16(PROBE_DOC, little, true)).unwrap();
            let library = Library::open(&dir.join("Libraries.xml"), "OpenSim Library").unwrap();
            assert_eq!(library.folder(library.root_id()).unwrap().version, 429);
            fs::remove_dir_all(&dir).unwrap();
        }
    }

    /// The encoding decisions, from probe runs of the pinned reader stack:
    /// the BOM decides first, a BOM-less file is sniffed for its null pattern,
    /// the declaration names the encoding of eight-bit files, and anything
    /// outside the encodings .NET carries is refused (probes: utf8-bom,
    /// utf16le-no-bom-nodecl, utf16be-no-bom-nodecl, decl-latin1-high,
    /// decl-utf8-upper, decl-utf16-no-bom, decl-cp1252-ascii, bom-decl-mismatch,
    /// utf16le-decl-no-bom, invalid-utf8, utf16le-lone-surrogate, utf16le-odd).
    #[test]
    fn the_encoding_follows_bom_then_sniff_then_declaration() {
        // Accepted.
        assert!(decoded(PROBE_DOC.as_bytes()).is_ok());
        let mut utf8_bom = vec![0xEF, 0xBB, 0xBF];
        utf8_bom.extend_from_slice(PROBE_DOC.as_bytes());
        assert!(decoded(&utf8_bom).is_ok(), "utf8-bom");
        assert!(
            decoded(&utf16(PROBE_DOC, true, false)).is_ok(),
            "sniffed utf16le"
        );
        assert!(
            decoded(&utf16(PROBE_DOC, false, false)).is_ok(),
            "sniffed utf16be"
        );
        let mut latin1 = Vec::new();
        latin1.extend_from_slice(b"<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?>\n");
        for ch in
            "<Nini><Section Name=\"Café\"><Key Name=\"k\" Value=\"v\"/></Section></Nini>".chars()
        {
            latin1.push(u8::try_from(ch as u32).unwrap_or(b'?'));
        }
        let sections = decoded(&latin1).expect("declared latin1");
        assert_eq!(sections[0].get("k").map(String::as_str), Some("v"));
        // A complete document with one trailing odd byte: the pin's reader
        // stops at the root close and accepts it (probe: utf16le-odd).
        let mut odd = utf16(PROBE_DOC, true, true);
        odd.push(b'A');
        assert!(decoded(&odd).is_ok(), "utf16le-odd");

        // Refused: a wide declaration without a BOM (probe:
        // decl-utf16-no-bom: "There is no Unicode byte order mark"), an
        // encoding .NET has no provider for (decl-cp1252-ascii), a declaration
        // whose endianness contradicts the BOM (bom-decl-mismatch), a
        // declaration behind eight-bit bytes with wide content
        // (utf16le-decl-no-bom), bytes that are not valid UTF-8 (invalid-utf8)
        // and a lone surrogate (utf16le-lone-surrogate).
        assert!(
            decoded(
                b"<?xml version=\"1.0\" encoding=\"utf-16\"?>\n<Nini><Section Name=\"S\"/></Nini>"
            )
            .is_err()
        );
        assert!(decoded(
            b"<?xml version=\"1.0\" encoding=\"windows-1252\"?><Nini><Section Name=\"S\"/></Nini>"
        )
        .is_err());
        let mismatched = utf16(
            "<?xml version=\"1.0\" encoding=\"utf-16be\"?><Nini><Section Name=\"S\"/></Nini>",
            true,
            true,
        );
        assert!(decoded(&mismatched).is_err(), "bom-decl-mismatch");
        let mut wide_after_eight_bit = b"<?xml version=\"1.0\" encoding=\"utf-16le\"?>\n".to_vec();
        wide_after_eight_bit.extend_from_slice(&utf16(
            "<Nini><Section Name=\"S\"/></Nini>",
            true,
            false,
        ));
        assert!(
            decoded(&wide_after_eight_bit).is_err(),
            "utf16le-decl-no-bom"
        );
        assert!(decoded(b"<Nini>\xC3(\x3C/Nini>").is_err(), "invalid-utf8");
        let mut lone = utf16(PROBE_DOC, true, true);
        lone.extend_from_slice(&0xD800u16.to_le_bytes());
        assert!(decoded(&lone).is_err(), "utf16le-lone-surrogate");
    }

    /// Character references in attribute values: the predefined entities
    /// decode (probe: predef-in-attr, entity-in-key-name), a numeric reference
    /// decodes to its scalar (probes: numref-attr, numref-zero), and one XML
    /// does not allow becomes U+FFFD rather than an error. The pin
    /// contributes the code unit itself there (probe: numref-codes — the
    /// round-1 U+FFFD reading was the console's replacement, not the
    /// reader's value); a Rust string cannot carry a lone surrogate, so the
    /// substitution is Ferroan's forced divergence (docs/found/Q400.md),
    /// and the assertion below pins Ferroan's side of it. A reference to an
    /// undeclared name is refused in a value and in character data (probes:
    /// undefined-entity-attr, undefined-entity-text).
    #[test]
    fn character_references_decode_or_replace_without_error() {
        let doc = "<Nini><Section Name=\"S&amp;T\"><Key Name=\"a&amp;b\" Value=\"&lt;&gt;&amp;&quot;&apos;\"/><Key Name=\"hex\" Value=\"&#x41;\"/><Key Name=\"nul\" Value=\"&#0;\"/><Key Name=\"bad\" Value=\"&#xD800;&#x110000;\"/></Section></Nini>";
        let sections = parse_nini(doc).unwrap();
        assert_eq!(sections[0].get("a&b").map(String::as_str), Some("<>&\"'"));
        assert_eq!(sections[0].get("hex").map(String::as_str), Some("A"));
        assert_eq!(sections[0].get("nul").map(String::as_str), Some("\0"));
        assert_eq!(
            sections[0].get("bad").map(String::as_str),
            Some("\u{FFFD}\u{FFFD}")
        );
        assert!(
            parse_nini(
                "<Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"&foo;\"/></Section></Nini>"
            )
            .is_err()
        );
        assert!(parse_nini("<Nini><Section Name=\"S\">&foo;</Section></Nini>").is_err());
    }

    /// FIX 3: the bounded read enforces both allowances on the open handle, so
    /// a file that grew or was replaced after the metadata check cannot slip
    /// past them. The read stops one byte past the tighter allowance: enough
    /// to see the overrun, never the rest of the file.
    #[test]
    fn the_bounded_read_enforces_the_file_and_total_allowances() {
        // An exact fit reads whole.
        let exact = vec![b'x'; 16];
        let mut reader = exact.as_slice();
        assert_eq!(read_within(&mut reader, 16, 0, 64).unwrap().len(), 16);

        // One byte over the file allowance: refused after the allowance plus
        // one, not after the whole file.
        let over = vec![b'x'; 64];
        let mut reader = CountingRead::new(&over);
        assert!(matches!(
            read_within(&mut reader, 16, 0, 64),
            Err(LibraryError::TooLarge)
        ));
        assert_eq!(reader.read, 17);

        // The aggregate allowance binds when the file alone fits.
        let file = vec![b'x'; 16];
        let mut reader = CountingRead::new(&file);
        assert!(matches!(
            read_within(&mut reader, 64, 56, 64),
            Err(LibraryError::TooLarge)
        ));
        assert_eq!(reader.read, 9);

        // The aggregate at its exact limit reads whole.
        let file = vec![b'x'; 8];
        let mut reader = CountingRead::new(&file);
        assert_eq!(read_within(&mut reader, 64, 56, 64).unwrap().len(), 8);
    }

    struct CountingRead<'a> {
        rest: &'a [u8],
        read: usize,
    }

    impl<'a> CountingRead<'a> {
        fn new(rest: &'a [u8]) -> Self {
            Self { rest, read: 0 }
        }
    }

    impl Read for CountingRead<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let count = self.rest.len().min(buf.len());
            buf[..count].copy_from_slice(&self.rest[..count]);
            self.rest = &self.rest[count..];
            self.read += count;
            Ok(count)
        }
    }

    /// A control file over the per-file allowance is refused before it is read
    /// (docs/LIMITS.md, `library.file-bytes`).
    #[test]
    fn a_control_file_over_the_file_allowance_is_refused() {
        let dir = temp_dir("big");
        let mut bytes = b"<Nini><!--".to_vec();
        bytes.extend(std::iter::repeat_n(b'x', 2 * 1024 * 1024));
        bytes.extend_from_slice(b"--></Nini>");
        fs::write(dir.join("Libraries.xml"), &bytes).unwrap();
        assert!(matches!(
            Library::open(&dir.join("Libraries.xml"), "OpenSim Library"),
            Err(LibraryError::TooLarge)
        ));
        fs::remove_dir_all(&dir).unwrap();
    }

    /// Documents the pinned reader accepts, each with the probe that showed
    /// it: comments, character data, CDATA, processing instructions, a DOCTYPE
    /// before the root, single-quoted attributes, whitespace and tabs around
    /// `=`, an empty value, a `>` inside a value, a self-closing root, and
    /// whitespace, a comment or a PI after the root close.
    #[test]
    fn well_formed_documents_load() {
        let cases: &[(&str, &str)] = &[
            (
                "comments",
                "<Nini><!-- c --><Section Name=\"S\"><Key Name=\"k\" Value=\"v\"/></Section><!-- t --></Nini>",
            ),
            (
                "text-nodes",
                "<Nini>text<Section Name=\"S\"><Key Name=\"k\" Value=\"v\"/></Section></Nini>",
            ),
            ("cdata", "<Nini><![CDATA[x]]><Section Name=\"S\"/></Nini>"),
            ("pi", "<Nini><?php x ?><Section Name=\"S\"/></Nini>"),
            (
                "pi-xmlfoo",
                "<?xmlfoo x ?><Nini><Section Name=\"S\"/></Nini>",
            ),
            (
                "doctype",
                "<!DOCTYPE Nini><Nini><Section Name=\"S\"/></Nini>",
            ),
            (
                "doctype-subset",
                "<!DOCTYPE Nini [<!ENTITY e \"x\">]><Nini><Section Name=\"S\"/></Nini>",
            ),
            (
                "single-quotes",
                "<Nini><Section Name='S'><Key Name='k' Value='v'/></Section></Nini>",
            ),
            (
                "tab-around-equals",
                "<Nini><Section Name\t=\t\"S\"/></Nini>",
            ),
            (
                "empty-attr-value",
                "<Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"\"/></Section></Nini>",
            ),
            (
                "gt-in-attr",
                "<Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"a>b\"/></Section></Nini>",
            ),
            (
                "root-attr",
                "<Nini version=\"1\"><Section Name=\"S\"/></Nini>",
            ),
            ("root-self-closing", "<Nini/>"),
            (
                "space-after-root",
                "<Nini><Section Name=\"S\"/></Nini> \t\n",
            ),
            (
                "comment-after-root",
                "<Nini><Section Name=\"S\"/></Nini><!-- t -->",
            ),
            (
                "pi-after-root",
                "<Nini><Section Name=\"S\"/></Nini><?php x ?>",
            ),
            (
                "decl",
                "<?xml version=\"1.0\"?><Nini><Section Name=\"S\"/></Nini>",
            ),
            (
                "decl-standalone",
                "<?xml version=\"1.0\" standalone=\"yes\"?><Nini><Section Name=\"S\"/></Nini>",
            ),
            (
                "key-with-children",
                "<Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"v\"><x/></Key></Section></Nini>",
            ),
            (
                "key-at-root",
                "<Nini><Key Name=\"k\" Value=\"v\"/><Section Name=\"S\"><Key Name=\"b\" Value=\"2\"/></Section></Nini>",
            ),
        ];
        for (tag, doc) in cases {
            assert!(parse_nini(doc).is_ok(), "refused {tag}: {doc}");
        }
        // A self-closing root loads no sections; the sectionless document
        // still parses (probes: self-closing, empty).
        assert!(parse_nini("<Nini/>").unwrap().is_empty());
    }

    /// Documents the pinned reader refuses, each with the probe that showed
    /// it. The list is the review's well-formedness surface: an unclosed or
    /// mismatched element, a second root, character data at the root level,
    /// comments and declarations out of place, malformed tags and attributes,
    /// and characters XML does not allow.
    #[test]
    fn ill_formed_documents_are_refused() {
        let cases: &[(&str, &str)] = &[
            (
                "missing-close",
                "<Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"v\"/></Section>",
            ),
            (
                "mismatched-close",
                "<Nini><Section Name=\"S\"></SectionX></Nini>",
            ),
            (
                "unclosed-key",
                "<Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"v\"></Section></Nini>",
            ),
            ("two-roots", "<Nini/><Nini/>"),
            ("empty", ""),
            ("decl-only", "<?xml version=\"1.0\"?>"),
            ("text-before-root", "x<Nini/>"),
            ("text-after-root", "<Nini></Nini>trailing"),
            ("unquoted-attr", "<Nini><Section Name=S/></Nini>"),
            ("dup-attr", "<Nini><Section Name=\"S\" Name=\"T\"/></Nini>"),
            ("attr-no-value", "<Nini><Section Name/></Nini>"),
            ("control-byte", "<Nini>\x01<Section Name=\"S\"/></Nini>"),
            ("nul-in-text", "<Nini>a\0b<Section Name=\"S\"/></Nini>"),
            (
                "bare-amp",
                "<Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"a&b\"/></Section></Nini>",
            ),
            ("bare-lt-text", "<Nini>a < b<Section Name=\"S\"/></Nini>"),
            (
                "stray-close-brackets",
                "<Nini>]]><Section Name=\"S\"/></Nini>",
            ),
            (
                "undeclared-prefix",
                "<Nini><foo:Section Name=\"S\"/></Nini>",
            ),
            (
                "unterminated-comment",
                "<Nini><!-- x<Section Name=\"S\"/></Nini>",
            ),
            (
                "comment-double-dash",
                "<Nini><!-- a--b --><Section Name=\"S\"/></Nini>",
            ),
            (
                "comment-dash-end",
                "<Nini><!--x---><Section Name=\"S\"/></Nini>",
            ),
            (
                "endtag-with-attr",
                "<Nini><Section Name=\"S\"></Section x=\"1\"></Nini>",
            ),
            (
                "lt-in-attr",
                "<Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"a<b\"/></Section></Nini>",
            ),
            ("space-before-decl", " <?xml version=\"1.0\"?><Nini/>"),
            (
                "comment-before-decl",
                "<!-- c --><?xml version=\"1.0\"?><Nini/>",
            ),
            (
                "second-decl",
                "<?xml version=\"1.0\"?><?xml version=\"1.0\"?><Nini/>",
            ),
            ("decl-no-version", "<?xml encoding=\"utf-8\"?><Nini/>"),
            ("decl-version-11", "<?xml version=\"1.1\"?><Nini/>"),
            ("version-2", "<?xml version=\"2.0\"?><Nini/>"),
            (
                "decl-unknown-attr",
                "<?xml version=\"1.0\" foo=\"1\"?><Nini/>",
            ),
            (
                "standalone-maybe",
                "<?xml version=\"1.0\" standalone=\"maybe\"?><Nini/>",
            ),
            ("upper-xml-decl", "<?XML version=\"1.0\"?><Nini/>"),
            ("pi-empty", "<??><Nini/>"),
            ("pi-space", "<? ?><Nini/>"),
            (
                "plain-pi-before-root",
                "<?php echo '<?xml version=\"1.0\"?>' ?><Nini/>",
            ),
            ("doctype-after-root", "<Nini/><!DOCTYPE Nini>"),
            ("doctype-no-name", "<!DOCTYPE><Nini/>"),
            ("entity-outside-doctype", "<!ENTITY e \"x\"><Nini/>"),
            ("bad-pseudo-cdata", "<![x]]><Nini/>"),
            ("name-digit", "<Nini><1Section/></Nini>"),
            ("upper-case-root", "<NINI><Section Name=\"S\"/></NINI>"),
            ("lower-case-root", "<nini><Section Name=\"S\"/></nini>"),
            ("foreign-root", "<Other><Section Name=\"S\"/></Other>"),
        ];
        for (tag, doc) in cases {
            assert!(parse_nini(doc).is_err(), "accepted {tag}: {doc}");
        }
    }

    #[test]
    fn a_missing_control_file_is_an_error_without_its_path() {
        let error = Library::open(Path::new("/no/such/ferroan-library.xml"), "OpenSim Library");
        assert!(matches!(error, Err(LibraryError::Missing)));
        assert!(!error.unwrap_err().to_string().contains('/'));
    }

    /// The shipped library, when the pinned checkout is present. Ordinary CI
    /// skips this; the live harness compares the same file through the region.
    #[test]
    fn the_pinned_library_loads_when_the_checkout_is_present() {
        const PIN: &str = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";
        let Some(root) = reference_root() else {
            eprintln!("reference checkout not found; the shipped library was not loaded");
            return;
        };
        let checkout = root.join("OpenSim-Tranquillity");
        match checkout_head(&checkout) {
            Some(head) if head == PIN => {}
            Some(head) => {
                eprintln!(
                    "OpenSim-Tranquillity is at {head}, not {PIN}; the shipped library was not loaded"
                );
                return;
            }
            None => {
                eprintln!("could not read the revision; the shipped library was not loaded");
                return;
            }
        }
        let path = checkout
            .join("Source/OpenSim.Services.InventoryService/AppData/inventory/Libraries.xml");
        let library = Library::open(&path, "OpenSim Library").unwrap_or_else(|error| {
            panic!("shipped library did not load: {error}");
        });
        assert_eq!(library.folder(library.root_id()).unwrap().version, 429);
        let item = library
            .item(Uuid::parse_str("00000000-0000-2222-4444-100000001000").unwrap())
            .expect("4-tile2");
        assert_eq!(item.name, "4-tile2");
        assert_eq!(
            item.asset_id,
            Uuid::parse_str("00000000-0000-2222-3333-100000001000").unwrap()
        );
        assert!(library.child_folders(library.root_id()).len() > 1);
        assert!(library.items.len() > 10);
    }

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
        let output = std::process::Command::new("git")
            .arg("-C")
            .arg(checkout)
            .args(["rev-parse", "HEAD"])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let text = String::from_utf8(output.stdout).ok()?;
        let head = text.trim();
        if head.len() == 40 && head.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            Some(head.to_string())
        } else {
            None
        }
    }
}

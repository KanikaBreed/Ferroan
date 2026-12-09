// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Q28f: this crate can drive the in-process library loader. C# Robust's
//! login loads `[LoginService] LibraryService` in process
//! (LLLoginService.cs:278-284), and the service reads
//! `[LibraryService] LibraryName` and `DefaultLibrary`
//! (LibraryService.cs:90-94, defaults `OpenSim Library` and
//! `inventory/Libraries.xml` at :87-88). The loader is
//! `ferroan_services::library`, moved here from `ferroan-region` unchanged;
//! P1.13 (login) is its consumer. This test walks that config-to-loader
//! path from this crate's own dependency graph over a small tree, which is
//! the usability the row asks for; the tree itself is compared with the pin
//! in `ferroan-services`' `library_tree` tests.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use ferroan_config::Config;
use ferroan_services::library::{Library, LibraryError};

static DIRS: AtomicUsize = AtomicUsize::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "ferroan-robust-library-{tag}-{}-{}",
            std::process::id(),
            DIRS.fetch_add(1, Ordering::SeqCst)
        ));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The two reads `LibraryService`'s constructor makes of
/// `[LibraryService]` (LibraryService.cs:90-94, defaults at :87-88): a key
/// the file does not set keeps its default, the section absent keeps both.
fn library_settings(config: &Config) -> (String, PathBuf) {
    let name = config
        .get("LibraryService", "LibraryName")
        .unwrap_or("OpenSim Library")
        .to_owned();
    let location = config
        .get("LibraryService", "DefaultLibrary")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("inventory/Libraries.xml"));
    (name, location)
}

/// The loader answers this crate's config path over a small tree: the root
/// carries the configured name and the `RootVersion`, the nested folders
/// come in load order, the items carry the pin's defaults for the keys the
/// files omit, and `items_by_id` filters unknown ids in request order.
#[test]
fn library_loads_through_the_robust_config_path() {
    let dir = TempDir::new("case");
    fs::create_dir_all(dir.path("sub")).unwrap();
    fs::write(
        dir.path("Libraries.xml"),
        b"<Nini>\n\
          <Section Name=\"OpenSim Standard Library\">\n\
          <Key Name=\"RootVersion\" Value=\"429\"/>\n\
          </Section>\n\
          <Section Name=\"Test Library\">\n\
          <Key Name=\"foldersFile\" Value=\"sub/Folders.xml\"/>\n\
          <Key Name=\"itemsFile\" Value=\"sub/Items.xml\"/>\n\
          </Section>\n\
          </Nini>",
    )
    .unwrap();
    fs::write(
        dir.path("sub/Folders.xml"),
        b"<Nini>\n\
          <Section Name=\"Parent Folder\">\n\
          <Key Name=\"folderID\" Value=\"00000112-000f-0000-0000-000100bba001\"/>\n\
          <Key Name=\"parentFolderID\" Value=\"00000112-000f-0000-0000-000100bba000\"/>\n\
          <Key Name=\"name\" Value=\"Parent Folder\"/>\n\
          <Key Name=\"type\" Value=\"20\"/>\n\
          </Section>\n\
          <Section Name=\"Nested Folder\">\n\
          <Key Name=\"folderID\" Value=\"00000112-000f-0000-0000-000100bba002\"/>\n\
          <Key Name=\"parentFolderID\" Value=\"00000112-000f-0000-0000-000100bba001\"/>\n\
          <Key Name=\"name\" Value=\"Nested Folder\"/>\n\
          <Key Name=\"type\" Value=\"-1\"/>\n\
          </Section>\n\
          </Nini>",
    )
    .unwrap();
    fs::write(
        dir.path("sub/Items.xml"),
        b"<Nini>\n\
          <Section Name=\"plain item\">\n\
          <Key Name=\"inventoryID\" Value=\"00000000-0000-2222-4444-100000001000\"/>\n\
          <Key Name=\"assetID\" Value=\"00000000-0000-2222-3333-100000001000\"/>\n\
          <Key Name=\"folderID\" Value=\"00000112-000f-0000-0000-000100bba001\"/>\n\
          <Key Name=\"name\" Value=\"plain\"/>\n\
          <Key Name=\"description\" Value=\"the plain item\"/>\n\
          </Section>\n\
          <Section Name=\"bare item\">\n\
          <Key Name=\"inventoryID\" Value=\"00000000-0000-2222-4444-100000001001\"/>\n\
          <Key Name=\"folderID\" Value=\"00000112-000f-0000-0000-000100bba002\"/>\n\
          <Key Name=\"name\" Value=\"bare\"/>\n\
          </Section>\n\
          </Nini>",
    )
    .unwrap();

    // The path as the ini carries it: forward slashes so the value reads
    // the same on every host.
    let control = dir.path("Libraries.xml");
    let control = control.to_string_lossy().replace('\\', "/");
    let config = Config::parse(&format!(
        "[LibraryService]\nLibraryName = \"Test Library\"\nDefaultLibrary = \"{control}\"\n"
    ))
    .expect("ini");
    let (name, location) = library_settings(&config);
    assert_eq!(name, "Test Library");
    let library = Library::open(Path::new(&location), &name).expect("the test tree loads");

    let root = library.root_id().to_string();
    assert_eq!(root, "00000112-000f-0000-0000-000100bba000");
    let root_folder = library.folder(library.root_id()).expect("root");
    assert_eq!(root_folder.name, "Test Library");
    assert_eq!(root_folder.version, 429, "the RootVersion section");
    assert_eq!(root_folder.type_code, 8);

    let children = library.child_folders(library.root_id());
    assert_eq!(children.len(), 1, "one top-level folder");
    let parent = children[0];
    assert_eq!(parent.name, "Parent Folder");
    assert_eq!(parent.type_code, 20);
    let nested = library.child_folders(parent.id);
    assert_eq!(nested.len(), 1, "the nested folder");
    assert_eq!(nested[0].name, "Nested Folder");
    assert_eq!(nested[0].type_code, -1);

    let plain = library
        .item("00000000-0000-2222-4444-100000001000".parse().unwrap())
        .expect("plain item");
    assert_eq!(plain.description, "the plain item");
    assert_eq!(
        plain.asset_id.to_string(),
        "00000000-0000-2222-3333-100000001000"
    );
    let bare = library
        .item("00000000-0000-2222-4444-100000001001".parse().unwrap())
        .expect("bare item");
    assert_eq!(
        bare.description, "bare",
        "the description defaults to the name"
    );
    assert_eq!(
        bare.asset_id.to_string(),
        bare.id.to_string(),
        "the asset id defaults to the item id"
    );
    assert_eq!(bare.current_permissions, 0x9e000);
    assert_eq!(bare.everyone_permissions, 0x9a000);
    assert_eq!(
        bare.group_permissions, 0,
        "GroupPermissions reads basePermissions"
    );

    assert_eq!(library.child_items(parent.id).len(), 1);
    assert_eq!(library.child_items(nested[0].id).len(), 1);
    // This crate does not depend on `uuid`; a folder id is a `Uuid` the item
    // map never holds, which stands in for the pin's unknown-id filter.
    let not_an_item = children[0].id;
    let found = library
        .items_by_id(&[bare.id, not_an_item, plain.id])
        .expect("two of three ids exist");
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].id, bare.id, "request order");
    assert_eq!(found[1].id, plain.id);
    assert!(library.items_by_id(&[not_an_item]).is_none());
}

/// Without the section the reads keep the pin's defaults, and the default
/// control path is relative: where no such file exists the loader answers
/// [`LibraryError::Missing`], the state the region's fetch caps turn into a
/// root-only library and P1.13's login wiring will answer the same way.
#[test]
fn library_defaults_and_the_missing_control_file() {
    let config = Config::parse("[AssetService]\nConnectionString = \"none\"\n").expect("ini");
    let (name, location) = library_settings(&config);
    assert_eq!(name, "OpenSim Library");
    assert_eq!(location, PathBuf::from("inventory/Libraries.xml"));
    assert!(!location.is_file(), "the test host has no ./inventory tree");
    let error = Library::open(&location, &name).expect_err("the default file is absent");
    assert!(matches!(error, LibraryError::Missing));
    let root_only = Library::root_only(&name);
    assert_eq!(
        root_only.root_id().to_string(),
        "00000112-000f-0000-0000-000100bba000"
    );
    assert_eq!(
        root_only.folder(root_only.root_id()).expect("root").name,
        "OpenSim Library"
    );
    assert!(root_only.child_folders(root_only.root_id()).is_empty());
}

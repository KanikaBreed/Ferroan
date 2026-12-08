// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! The Q400 review's four FIX cases, each with the probe result of the
//! pinned stack (nini-core 0.9.2.16, UtopiaSkye.OpenMetaverse 1.2.9,
//! .NET 10.0.14) that fixes the expectation. The probe rounds are the
//! `fix1-*` to `dtd-*` ids below; the harness that ran them is kept with
//! the Q400 work (not committed). A case the pin refuses is
//! [`LibraryError::Malformed`] and applies no section; a case the pin loads
//! loads with the version and keys the probe printed.

use std::fs;
use std::path::PathBuf;

use ferroan_region::library::{Library, LibraryError};
use uuid::Uuid;

const SEC429: &str = "<Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"/></Section>";

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("ferroan-library-review-{tag}-{}", Uuid::new_v4()));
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

fn load(files: &[(&str, &[u8])]) -> Result<Library, LibraryError> {
    let dir = TempDir::new("case");
    for (name, bytes) in files {
        fs::write(dir.path(name), bytes).unwrap();
    }
    let opened = Library::open(&dir.path("Libraries.xml"), "OpenSim Library");
    drop(dir);
    opened
}

fn control(bytes: &[u8]) -> Result<Library, LibraryError> {
    load(&[("Libraries.xml", bytes)])
}

fn refused(result: Result<Library, LibraryError>) {
    assert!(
        matches!(result, Err(LibraryError::Malformed)),
        "the pinned reader refuses this file; got {result:?}"
    );
}

fn version_of(library: &Library) -> i32 {
    library
        .folder(library.root_id())
        .map(|folder| folder.version)
        .unwrap_or(-1)
}

fn loaded(result: &Result<Library, LibraryError>, version: i32) {
    match result {
        Ok(library) => assert_eq!(
            version_of(library),
            version,
            "the pin's root version; the library loaded with another one"
        ),
        Err(error) => panic!("the pinned reader loads this file; got {error}"),
    }
}

// ---------------------------------------------------------------------------
// FIX 1: malformed XML the pinned reader refuses before applying a section.
// ---------------------------------------------------------------------------

/// probe: fix1-name-times. An element named `×` (U+00D7) is not a name the
/// pin's productions allow, wherever it sits: start, continuation,
/// attribute, processing-instruction target, DOCTYPE name or end tag. The
/// file is refused whole, so the complete section beside it applies nothing.
#[test]
fn an_element_named_times_is_refused_wherever_it_sits() {
    for doc in [
        format!("<Nini>{SEC429}<×/></Nini>"),
        "<Nini><×/></Nini>".to_owned(),
        format!(r#"<Nini><Section Name="S" ×="1"><Key Name="RootVersion" Value="429"/></Section></Nini>"#),
        format!("<Nini>{SEC429}<Key× Name=\"k\" Value=\"1\"/></Nini>"),
        format!("<Nini><?× x >{SEC429}</Nini>"),
        format!("<!DOCTYPE ×><Nini>{SEC429}</Nini>"),
        format!("<Nini>{SEC429}</×>"),
        format!("<Nini><×>{SEC429}</×></Nini>"),
        "<Nini><a×b/></Nini>".to_owned(),
    ] {
        refused(control(doc.as_bytes()));
    }
}

/// probe: fix1-name-middot, fix1-name-accent, fix1-name-pilcrow. The middle
/// dot continues a name and the accented e starts and continues one, as the
/// pin's table allows; the pilcrow is in no name position.
#[test]
fn names_the_pins_table_allows_load() {
    for doc in ["<Nini><a·b/></Nini>", "<Nini><aéb/></Nini>"] {
        let result = control(doc.as_bytes());
        assert!(result.is_ok(), "the pin's table allows this name; got {result:?}");
    }
    refused(control("<Nini><a¶b/></Nini>".as_bytes()));
}

/// probe: fix1-dup-attr-ns. Two attributes with the same local name and the
/// same namespace URI under different prefixes are one attribute twice: the
/// pin refuses "'q:x' is a duplicate attribute name" on the root, on a
/// Section and on an ignored element.
#[test]
fn duplicate_attributes_by_expanded_name_are_refused() {
    for doc in [
        r#"<Nini xmlns:p="urn:a" xmlns:q="urn:a" p:x="1" q:x="2">"#.to_owned() + SEC429 + "</Nini>",
        r#"<Nini xmlns:p="urn:a" xmlns:q="urn:a"><Section p:Name="S" q:Name="T"><Key Name="RootVersion" Value="429"/></Section></Nini>"#.to_owned(),
        r#"<Nini xmlns:p="urn:a" xmlns:q="urn:a"><Foo p:x="1" q:x="2"/>"#.to_owned() + SEC429 + "</Nini>",
    ] {
        refused(control(doc.as_bytes()));
    }
}

/// probe: fix1-dup-attr-other-uri, fix1-dup-attr-none-uri. Different URIs,
/// or no namespace against a namespace, are not duplicates.
#[test]
fn attributes_with_different_expanded_names_are_not_duplicates() {
    let other_uri = r#"<Nini xmlns:p="urn:a" xmlns:q="urn:b" p:x="1" q:x="2">"#.to_owned() + SEC429 + "</Nini>";
    loaded(&control(other_uri.as_bytes()), 429);
    let none_uri = r#"<Nini xmlns:p="urn:a" x="1" p:x="2">"#.to_owned() + SEC429 + "</Nini>";
    loaded(&control(none_uri.as_bytes()), 429);
    let xml_versus_plain =
        r#"<Nini xml:x="1" x="2">"#.to_owned() + SEC429 + "</Nini>";
    loaded(&control(xml_versus_plain.as_bytes()), 429);
}

/// probe: fix1-two-doctype. "Cannot have multiple DTDs": the second
/// declaration refuses the file even behind a comment; one declaration
/// beside comments and whitespace loads.
#[test]
fn a_second_doctype_is_refused() {
    let two = "<!DOCTYPE Nini><!DOCTYPE Nini><Nini>".to_owned() + SEC429 + "</Nini>";
    refused(control(two.as_bytes()));
    let misc = "<!DOCTYPE Nini><!-- c --><!DOCTYPE Nini><Nini>".to_owned() + SEC429 + "</Nini>";
    refused(control(misc.as_bytes()));
    let one = "<!-- c --><!DOCTYPE Nini><!-- t --><Nini>".to_owned() + SEC429 + "</Nini>";
    loaded(&control(one.as_bytes()), 429);
}
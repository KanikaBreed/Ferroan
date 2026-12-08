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

/// probe: fix1-decl-utf8-garbled. "System does not support 'u-t-f-8'
/// encoding": the declaration names an encoding the reader does not carry.
#[test]
fn a_garbled_encoding_name_is_refused() {
    let doc = format!(r#"{}<Nini>{}</Nini>"#, decl("u-t-f-8"), SEC429);
    refused(control(doc.as_bytes()));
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

fn decl(encoding: &str) -> String {
    format!(r#"<?xml version="1.0" encoding="{encoding}"?>"#)
}

fn key_doc(value: &str) -> String {
    format!("<Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"{value}\"/></Section></Nini>")
}

// ---------------------------------------------------------------------------
// FIX 2: valid files the old reader discarded (the encoding half).
// ---------------------------------------------------------------------------

/// probe: fix2-pi-xsl-then-doc, fix2-pi-xsl-bare, fix2-xmlfoo-then-doc,
/// fix2-decl-then-pi-xsl, fix2-pi-xsl-encoding-attr. A processing
/// instruction whose target starts with `xml` is not the declaration: the
/// pin loads the file whatever the PI carries, and an `encoding` attribute
/// inside it is not an encoding decision. A declaration behind a PI is
/// refused by the pin too (fix2-pi-xsl-then-decl).
#[test]
fn processing_instructions_are_not_encoding_declarations() {
    let xsl_then_doc = "<?xml-stylesheet type=\"text/xsl\" href=\"library.xsl\"?><Nini>".to_owned() + SEC429 + "</Nini>";
    loaded(&control(xsl_then_doc.as_bytes()), 429);
    let bare = "<?xml-stylesheet?><Nini>".to_owned() + SEC429 + "</Nini>";
    loaded(&control(bare.as_bytes()), 429);
    let xmlfoo = "<?xmlfoo x ?><Nini>".to_owned() + SEC429 + "</Nini>";
    loaded(&control(xmlfoo.as_bytes()), 429);
    let decl_then_xsl = r#"<?xml version="1.0"?><?xml-stylesheet type="text/xsl" href="library.xsl"?><Nini>"#.to_owned() + SEC429 + "</Nini>";
    loaded(&control(decl_then_xsl.as_bytes()), 429);
    let encoding_attr = r#"<?xml-stylesheet encoding="windows-1252" ?><Nini>"#.to_owned() + SEC429 + "</Nini>";
    loaded(&control(encoding_attr.as_bytes()), 429);
    let xsl_then_decl = "<?xml-stylesheet type=\"text/xsl\" href=\"library.xsl\"?><?xml version=\"1.0\"?><Nini>".to_owned() + SEC429 + "</Nini>";
    refused(control(xsl_then_decl.as_bytes()));
}

/// probe: enc8-i_s_o_-_i_r_-_1_0_0, enc8-i_s_o_-_i_r_-_6 and the registry
/// dump. The IANA names resolve in the pin's registry: iso-ir-100 is
/// ISO-8859-1 and iso-ir-6 is US-ASCII, which replaces a high byte with
/// `?` instead of refusing it.
#[test]
fn the_iana_encoding_aliases_load() {
    // iso-ir-100 over Latin-1 content with a high byte.
    let mut latin1 = Vec::new();
    latin1.extend_from_slice(decl("iso-ir-100").as_bytes());
    for ch in "<Nini><Section Name=\"Café\"><Key Name=\"RootVersion\" Value=\"429\"/></Section></Nini>".chars() {
        latin1.push(u8::try_from(ch as u32).unwrap_or(b'?'));
    }
    let result = control(&latin1);
    loaded(&result, 429);
    // iso-ir-6 over UTF-8 content with a high byte: the pin replaces.
    let ascii = format!(r#"{}<Nini><Section Name="Café"><Key Name="RootVersion" Value="429"/></Section></Nini>"#, decl("iso-ir-6"));
    loaded(&control(ascii.as_bytes()), 429);
}

/// probe: strict-utf-8, strict-unicode-1-1-utf-8, strict-nodecl. The
/// `utf-8` declaration takes the pin's throwing decoder and refuses an
/// invalid byte; the IANA alias takes the replacing one and loads.
#[test]
fn utf8_strictness_follows_the_name() {
    // The invalid pair sits in ignored character data: the strict decoder
    // refuses the bytes, the replacing one loads the document.
    let body = b"<Nini>\xC3(<Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"/></Section></Nini>".to_vec();
    for name in [decl("utf-8"), decl("UTF-8")] {
        let mut doc = name.into_bytes();
        doc.extend_from_slice(&body);
        refused(control(&doc));
    }
    let mut lenient = decl("unicode-1-1-utf-8").into_bytes();
    lenient.extend_from_slice(&body);
    loaded(&control(&lenient), 429);
    refused(control(&body));
}

/// probe: edge-ucs4-over-wide, edge-ucs4-over-8bit. The `ucs-4` declaration
/// is the one name the pin ignores: the BOM or the default decides, and the
/// file loads under either.
#[test]
fn the_ucs4_declaration_is_ignored() {
    let wide = utf16(&(decl("ucs-4") + &key_doc("v")), true, true);
    assert!(control(&wide).is_ok());
    let plain = format!(r#"{}{}"#, decl("ucs-4"), key_doc("v"));
    assert!(control(plain.as_bytes()).is_ok());
}

/// probe: enc8-*, encw-*, decode*, edge-utf16-over-utf32. The registry's
/// exact alias set decides, case-insensitively: every name the pin's
/// registry carries loads under its own encoding, and every name it does
/// not carry is refused.
#[test]
fn the_encoding_alias_table_matches_the_registry() {
    // 8-bit documents under the 8-bit families.
    for name in [
        "utf-8", "UTF-8", "Utf-8", "unicode-1-1-utf-8", "us-ascii", "ascii", "ANSI_X3.4-1968",
        "ansi_x3.4-1986", "iso-ir-6", "iso646-us", "csascii", "us", "iso-8859-1", "iso8859-1",
        "latin1", "Latin1", "l1", "cp819", "ibm819", "csisolatin1", "iso-ir-100", "iso_8859-1",
        "iso_8859-1:1987",
    ] {
        let doc = format!(r#"{}{}"#, decl(name), key_doc("v"));
        assert!(control(doc.as_bytes()).is_ok(), "the pin carries {name}; got refusal");
    }
    // The names the registry does not carry.
    for name in [
        "utf8", "csutf8", "u-t-f-8", "utf_8", "utf 8", "utf8 ", " utf-8", "us_ascii",
        "ansix341968", "ansi_x3.4_1968", "iso646irv6", "iso88591", "latin", "iso8859", "utf16",
        "utf_16", "csunicode", "unicodefeff", "utf32", "ucs-3", "ucs-5", "ucs", "ucs_4", "ucs4",
        "us-3", "utf-0", "utf-9", "utf-128", "utf-4", "csucs4", "iso-ir-1", "unicode-1-1-utf-16",
        "utf-16-8", "unicodefffe-1", "ochar", "iso-10646-UCS-4", "windows-1252", "cp1252",
        "utf-7", "unicode-1-1-utf-7", "x",
    ] {
        let doc = format!(r#"{}{}"#, decl(name), key_doc("v"));
        refused(control(doc.as_bytes()));
    }
}

/// probe: decodeW-*, decode8-*, wide-*. The wide families: a native name
/// needs the BOM, an explicit endianness name decodes as it says, and a
/// document in the other endianness is refused.
#[test]
fn wide_encodings_need_the_bom_or_their_own_endianness() {
    // Native names over a UTF-16 BOM document, both endiannesses.
    for name in ["utf-16", "ucs-2", "iso-10646-UCS-2"] {
        assert!(control(&utf16(&(decl(name) + &key_doc("v")), true, true)).is_ok(), "{name} le");
        assert!(control(&utf16(&(decl(name) + &key_doc("v")), false, true)).is_ok(), "{name} be");
    }
    // Native names over 8-bit content: "There is no Unicode byte order mark".
    for name in ["utf-16", "ucs-2", "iso-10646-UCS-2"] {
        let doc = format!(r#"{}{}"#, decl(name), key_doc("v"));
        refused(control(doc.as_bytes()));
    }
    // Explicit endianness names.
    assert!(control(&utf16(&(decl("utf-16le") + &key_doc("v")), true, true)).is_ok());
    assert!(control(&utf16(&(decl("utf-16be") + &key_doc("v")), false, true)).is_ok());
    assert!(control(&utf16(&(decl("unicode") + &key_doc("v")), true, true)).is_ok());
    assert!(control(&utf16(&(decl("unicodefffe") + &key_doc("v")), false, true)).is_ok());
    // A utf-32 declaration over a UTF-16LE BOM document is refused: the
    // declaration names the endianness and the bytes are not that.
    refused(control(&utf16(&(decl("utf-32") + &key_doc("v")), true, true)));
    // A utf-16 declaration over a UTF-32 BOM document is refused.
    let mut utf32le = vec![0xFF, 0xFE, 0x00, 0x00];
    for ch in (decl("utf-16") + &key_doc("v")).chars() {
        utf32le.extend_from_slice(&(ch as u32).to_le_bytes());
    }
    refused(control(&utf32le));
    // Mismatched endianness.
    assert!(control(&utf16(&(decl("utf-16be") + &key_doc("v")), true, true)).is_err());
    assert!(control(&utf16(&(decl("utf-16le") + &key_doc("v")), false, true)).is_err());
    assert!(control(&utf16(&(decl("unicode") + &key_doc("v")), false, true)).is_err());
    assert!(control(&utf16(&(decl("unicodefffe") + &key_doc("v")), true, true)).is_err());
    // utf-32 over its own BOM document.
    let mut utf32be_doc = vec![0x00, 0x00, 0xFE, 0xFF];
    for unit in (decl("utf-32be") + &key_doc("v")).chars() {
        utf32be_doc.extend_from_slice(&(unit as u32).to_be_bytes());
    }
    assert!(control(&utf32be_doc).is_ok());
    // A complete UTF-16LE document without BOM under its own declaration.
    let full = utf16(&(decl("utf-16le") + &key_doc("v")), true, false);
    assert!(control(&full).is_ok());
}
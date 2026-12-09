// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! The Q400 review's four FIX cases, each with the probe result of the
//! pinned stack (nini-core 0.9.2.16, UtopiaSkye.OpenMetaverse 1.2.9,
//! .NET 10.0.14) that fixes the expectation. The probe rounds are the
//! `fix1-*` to `dtd-*` ids below; the harness that ran them is
//! `tools/nini-oracle`, and its recorded rounds are
//! `fixtures/nini/round.txt`, so every expectation here is reproducible
//! from the committed pin (see the tool's README). A case the pin refuses
//! is [`LibraryError::Malformed`] and applies no section; a case the pin
//! loads loads with the version and keys the probe printed.

use std::fs;
use std::path::PathBuf;
// Only the cfg(unix) named-pipe tests at the foot of the file use these: on
// Windows those tests are not compiled, and an ungated import would be an
// unused-import error there (the CI checks run with warnings as errors).
#[cfg(unix)]
use std::sync::mpsc;
#[cfg(unix)]
use std::time::Duration;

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
        r#"<Nini><Section Name="S" ×="1"><Key Name="RootVersion" Value="429"/></Section></Nini>"#
            .to_owned(),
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
        assert!(
            result.is_ok(),
            "the pin's table allows this name; got {result:?}"
        );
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
    let other_uri =
        r#"<Nini xmlns:p="urn:a" xmlns:q="urn:b" p:x="1" q:x="2">"#.to_owned() + SEC429 + "</Nini>";
    loaded(&control(other_uri.as_bytes()), 429);
    let none_uri = r#"<Nini xmlns:p="urn:a" x="1" p:x="2">"#.to_owned() + SEC429 + "</Nini>";
    loaded(&control(none_uri.as_bytes()), 429);
    let xml_versus_plain = r#"<Nini xml:x="1" x="2">"#.to_owned() + SEC429 + "</Nini>";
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
    let xsl_then_doc = "<?xml-stylesheet type=\"text/xsl\" href=\"library.xsl\"?><Nini>".to_owned()
        + SEC429
        + "</Nini>";
    loaded(&control(xsl_then_doc.as_bytes()), 429);
    let bare = "<?xml-stylesheet?><Nini>".to_owned() + SEC429 + "</Nini>";
    loaded(&control(bare.as_bytes()), 429);
    let xmlfoo = "<?xmlfoo x ?><Nini>".to_owned() + SEC429 + "</Nini>";
    loaded(&control(xmlfoo.as_bytes()), 429);
    let decl_then_xsl =
        r#"<?xml version="1.0"?><?xml-stylesheet type="text/xsl" href="library.xsl"?><Nini>"#
            .to_owned()
            + SEC429
            + "</Nini>";
    loaded(&control(decl_then_xsl.as_bytes()), 429);
    let encoding_attr =
        r#"<?xml-stylesheet encoding="windows-1252" ?><Nini>"#.to_owned() + SEC429 + "</Nini>";
    loaded(&control(encoding_attr.as_bytes()), 429);
    let xsl_then_decl =
        "<?xml-stylesheet type=\"text/xsl\" href=\"library.xsl\"?><?xml version=\"1.0\"?><Nini>"
            .to_owned()
            + SEC429
            + "</Nini>";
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
    for ch in
        "<Nini><Section Name=\"Café\"><Key Name=\"RootVersion\" Value=\"429\"/></Section></Nini>"
            .chars()
    {
        latin1.push(u8::try_from(ch as u32).unwrap_or(b'?'));
    }
    let result = control(&latin1);
    loaded(&result, 429);
    // iso-ir-6 over UTF-8 content with a high byte: the pin replaces.
    let ascii = format!(
        r#"{}<Nini><Section Name="Café"><Key Name="RootVersion" Value="429"/></Section></Nini>"#,
        decl("iso-ir-6")
    );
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

/// probe: enc8-*, encw-*, odd-*, decode*, edge-utf16-over-utf32 and the
/// alias lines of the oracle's round 20. The registry's exact alias set
/// decides, case-insensitively. This test holds no list of its own:
/// `tools/nini-oracle` ran every candidate name through the pinned
/// reader over an eight-bit and a wide document and recorded each
/// verdict in `fixtures/nini/round.txt`; Ferroan must give the pin's
/// verdict on every line, and every registry key of the round's dump
/// must carry a line.
#[test]
fn the_encoding_alias_table_matches_the_registry() {
    let fixture = oracle_fixture();
    let rows = alias_rows(&fixture);
    assert!(
        rows.len() >= 100,
        "the fixture's alias table looks truncated: {} rows",
        rows.len()
    );
    for (name, layout, loads) in &rows {
        let result = match layout.as_str() {
            "8bit" => control(format!(r#"{}{}"#, decl(name), key_doc("v")).as_bytes()),
            "wide" => control(&utf16(&(decl(name) + &key_doc("v")), true, true)),
            other => panic!("the fixture carries an unknown layout {other} for {name}"),
        };
        if *loads {
            assert!(
                result.is_ok(),
                "the pin loads {name} over a {layout} document; Ferroan refused: {result:?}"
            );
        } else {
            refused(result);
        }
    }
    for key in registry_keys(&fixture) {
        assert!(
            rows.iter()
                .any(|(name, layout, _)| name == &key && layout == "8bit"),
            "the registry key {key} carries no alias row"
        );
    }
}

/// The oracle fixture every expectation in this file is reproducible
/// from: `tools/nini-oracle`'s recorded round on the pinned stack.
fn oracle_fixture() -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/nini/round.txt");
    fs::read_to_string(&path).unwrap_or_else(|error| {
        panic!(
            "the nini oracle fixture is missing at {}: {error}; \
             run `dotnet run --project tools/nini-oracle -c Release -- fixtures/nini`",
            path.display()
        )
    })
}

/// The fixture's `alias|<name>|<layout>|OK ...` and
/// `alias|<name>|<layout>|REFUSED|...` lines as (name, layout, the pin
/// loads it).
fn alias_rows(fixture: &str) -> Vec<(String, String, bool)> {
    fixture
        .lines()
        .filter_map(|line| line.strip_prefix("alias|"))
        .map(|rest| {
            let mut parts = rest.split('|');
            let name = parts.next().unwrap().to_owned();
            let layout = parts.next().unwrap().to_owned();
            let verdict = parts.next().unwrap();
            let loads = if verdict.starts_with("OK") {
                true
            } else if verdict.starts_with("REFUSED") {
                false
            } else {
                panic!("the fixture carries an unknown alias verdict {verdict} for {name}")
            };
            (name, layout, loads)
        })
        .collect()
}

/// The sorted keys of the fixture's `EncodingTable.s_nameToCodePage`
/// dump.
fn registry_keys(fixture: &str) -> Vec<String> {
    let mut lines = fixture.lines();
    let header = loop {
        match lines.next() {
            Some(line) if line.starts_with("registry EncodingTable.s_nameToCodePage keys ") => {
                break line;
            }
            Some(_) => {}
            None => panic!("the fixture carries no registry key dump"),
        }
    };
    let count: usize = header
        .rsplit(' ')
        .next()
        .unwrap()
        .trim_end_matches(':')
        .parse()
        .expect("the registry key count");
    (0..count)
        .map(|_| lines.next().unwrap().to_owned())
        .collect()
}

/// probe: decodeW-*, decode8-*, wide-*. The wide families: a native name
/// needs the BOM, an explicit endianness name decodes as it says, and a
/// document in the other endianness is refused.
#[test]
fn wide_encodings_need_the_bom_or_their_own_endianness() {
    // Native names over a UTF-16 BOM document, both endiannesses.
    for name in ["utf-16", "ucs-2", "iso-10646-UCS-2"] {
        assert!(
            control(&utf16(&(decl(name) + &key_doc("v")), true, true)).is_ok(),
            "{name} le"
        );
        assert!(
            control(&utf16(&(decl(name) + &key_doc("v")), false, true)).is_ok(),
            "{name} be"
        );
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
    refused(control(&utf16(
        &(decl("utf-32") + &key_doc("v")),
        true,
        true,
    )));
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

fn oversized(result: Result<Library, LibraryError>) {
    assert!(
        matches!(result, Err(LibraryError::TooLarge)),
        "the bound must refuse this file; got {result:?}"
    );
}

// ---------------------------------------------------------------------------
// FIX 2: valid files the old reader discarded (the entity half).
// ---------------------------------------------------------------------------

/// probe: fix2-entity-literal. One internal entity whose literal value is
/// 429: the pin resolves `&v;` in the attribute and loads.
#[test]
fn an_internal_entity_loads() {
    let doc = "<!DOCTYPE Nini [<!ENTITY v \"429\">]><Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"&v;\"/></Section></Nini>";
    loaded(&control(doc.as_bytes()), 429);
}

/// probe: fix2-entity-charrefs, fix2-entity-nested, edge-entity-in-subset.
/// Character references inside an entity value resolve, and an entity whose
/// value references two earlier entities expands to both.
#[test]
fn entity_values_resolve_references_and_nesting() {
    let charrefs = "<!DOCTYPE Nini [<!ENTITY v \"&#52;&#50;&#57;\">]><Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"&v;\"/></Section></Nini>";
    loaded(&control(charrefs.as_bytes()), 429);
    let nested = "<!DOCTYPE Nini [<!ENTITY a \"2\"><!ENTITY b \"&a;&a;\">]><Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"&b;\"/></Section></Nini>";
    loaded(&control(nested.as_bytes()), 22);
}

/// probe: fix2-entity-key-name, fix2-entity-text, fix2-entity-empty,
/// fix2-entity-in-ignored. Entities resolve in a Key's Name, in ignored
/// character data and in an ignored element's attribute; an empty value is
/// an ordinary value.
#[test]
fn entities_resolve_in_names_text_and_ignored_elements() {
    let in_name = "<!DOCTYPE Nini [<!ENTITY n \"RootVersion\">]><Nini><Section Name=\"S\"><Key Name=\"&n;\" Value=\"429\"/></Section></Nini>";
    loaded(&control(in_name.as_bytes()), 429);
    let in_text = "<!DOCTYPE Nini [<!ENTITY v \"429\">]><Nini><Section Name=\"S\">&v;<Key Name=\"RootVersion\" Value=\"429\"/></Section></Nini>";
    loaded(&control(in_text.as_bytes()), 429);
    let empty = "<!DOCTYPE Nini [<!ENTITY e \"\">]><Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"/><Key Name=\"e\" Value=\"&e;\"/></Section></Nini>";
    loaded(&control(empty.as_bytes()), 429);
    let ignored = "<!DOCTYPE Nini [<!ENTITY v \"429\">]><Nini><Foo a=\"&v;\"/>".to_owned()
        + SEC429
        + "</Nini>";
    loaded(&control(ignored.as_bytes()), 429);
}

/// probe: fix2-entity-redef. A repeated entity declaration is ignored: the
/// first value wins, and the file loads.
#[test]
fn a_repeated_entity_declaration_keeps_the_first_value() {
    let doc = "<!DOCTYPE Nini [<!ENTITY v \"1\"><!ENTITY v \"429\">]><Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"&v;\"/></Section></Nini>";
    loaded(&control(doc.as_bytes()), 1);
}

/// probe: fix2-entity-amp, fix2-entity-lt. A character reference inside an
/// entity value resolves at the reference, and the literal `<` an entity
/// contributes to an attribute value is ordinary text to the pin.
#[test]
fn entity_values_keep_resolved_references() {
    let amp = "<!DOCTYPE Nini [<!ENTITY e \"a&amp;b\">]><Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"/><Key Name=\"e\" Value=\"&e;\"/></Section></Nini>";
    loaded(&control(amp.as_bytes()), 429);
    let lt = "<!DOCTYPE Nini [<!ENTITY e \"a&lt;b\">]><Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"/><Key Name=\"e\" Value=\"&e;\"/></Section></Nini>";
    loaded(&control(lt.as_bytes()), 429);
}

/// probe: fix2-entity-external, dtd-external-text, dtd-external-unreferenced.
/// An external entity reference in an attribute value is refused; the same
/// reference in ignored character data loads, and an unreferenced external
/// declaration loads.
#[test]
fn external_entities_are_refused_in_attributes_but_not_in_text() {
    let in_attr = "<!DOCTYPE Nini [<!ENTITY e SYSTEM \"ext.txt\">]><Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"&e;\"/></Section></Nini>";
    refused(control(in_attr.as_bytes()));
    let in_text = "<!DOCTYPE Nini [<!ENTITY e SYSTEM \"ext.txt\">]><Nini><Section Name=\"S\">&e;<Key Name=\"k\" Value=\"v\"/></Section></Nini>";
    assert!(control(in_text.as_bytes()).is_ok());
    let unreferenced =
        "<!DOCTYPE Nini [<!ENTITY e SYSTEM \"ext.txt\">]><Nini>".to_owned() + SEC429 + "</Nini>";
    loaded(&control(unreferenced.as_bytes()), 429);
}

/// probe: fix2-entity-param, fix2-entity-undeclared-in-subset-use. A
/// parameter entity is not a general entity: `&pe;` is an undeclared
/// reference, and so is a name the subset never declared.
#[test]
fn parameter_entities_are_not_general_entities() {
    let param = "<!DOCTYPE Nini [<!ENTITY % pe \"429\">]><Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"&pe;\"/></Section></Nini>";
    refused(control(param.as_bytes()));
    let undeclared = "<!DOCTYPE Nini [<!ENTITY v \"429\">]><Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"&w;\"/></Section></Nini>";
    refused(control(undeclared.as_bytes()));
}

/// probe: dtd-chain-10. An entity value may reference an entity declared
/// after it: the pin resolves at use, and the chain loads.
#[test]
fn an_entity_value_may_reference_a_later_declaration() {
    let mut dtd = String::from("<!DOCTYPE Nini [");
    for i in 0..10 {
        dtd.push_str(&format!("<!ENTITY e{i} \"&e{};\">", i + 1));
    }
    dtd.push_str("<!ENTITY e10 \"429\">]>");
    let doc = dtd
        + "<Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"&e0;\"/></Section></Nini>";
    loaded(&control(doc.as_bytes()), 429);
}

/// probe: dtd-junk, dtd-element-times, dtd-notation-times,
/// dtd-bare-amp-value, dtd-lt-value, dtd-param-ref, dtd-unterminated-subset,
/// dtd-comment-bad-in-subset, edge-entity-times. The subset holds only
/// comments and well-named declarations; junk, a bad name, a bare `&`, a
/// `<`, a `%` reference and an unterminated subset are all refused.
#[test]
fn malformed_subsets_are_refused() {
    let cases = [
        "<!DOCTYPE Nini [garbage garbage]><Nini><Section Name=\"S\"/></Nini>".to_owned(),
        "<!DOCTYPE Nini [<!ELEMENT × (a)>]><Nini/>".to_owned(),
        "<!DOCTYPE Nini [<!NOTATION × SYSTEM \"x\">]><Nini/>".to_owned(),
        "<!DOCTYPE Nini [<!ENTITY × \"429\">]><Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"&×;\"/></Section></Nini>".to_owned(),
        "<!DOCTYPE Nini [<!ENTITY e \"a&b\">]><Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"&e;\"/></Section></Nini>".to_owned(),
        "<!DOCTYPE Nini [<!ENTITY e \"a<b\">]><Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"&e;\"/></Section></Nini>".to_owned(),
        "<!DOCTYPE Nini [<!ENTITY % pe \"429\">%pe;]><Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"v\"/></Section></Nini>".to_owned(),
        "<!DOCTYPE Nini [<!ENTITY e \"429\"><Nini><Section Name=\"S\"/></Nini>".to_owned(),
        "<!DOCTYPE Nini [<!-- a--b --><!ENTITY e \"429\">]><Nini><Section Name=\"S\"/></Nini>".to_owned(),
    ];
    for doc in cases {
        refused(control(doc.as_bytes()));
    }
}

/// probe: dtd-comment-in-subset, dtd-element-ok. A comment and an ELEMENT
/// declaration with a good name load beside an entity.
#[test]
fn well_formed_subset_declarations_load() {
    let comment = "<!DOCTYPE Nini [<!-- c --><!ENTITY e \"429\">]><Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"&e;\"/></Section></Nini>";
    assert!(
        control(comment.as_bytes()).is_ok(),
        "a comment beside an entity loads"
    );
    let element =
        "<!DOCTYPE Nini [<!ELEMENT Nini (Section+)>]><Nini>".to_owned() + SEC429 + "</Nini>";
    loaded(&control(element.as_bytes()), 429);
}

/// probe: dtd-external-system, dtd-external-public, dtd-external-legacy,
/// dtd-ext-and-subset, dtd-empty-subset, dtd-comment-only-subset,
/// dtd-unknown-kw, dtd-entity-lower, dtd-element-lower,
/// dtd-entity-system-unquoted, dtd-entity-public-one-id,
/// dtd-entity-value-gt, dtd-numeric-ref-in-value, dtd-entity-then-junk.
/// The declaration shapes around the subset, each as the probe printed it.
#[test]
fn doctype_shapes_follow_the_pin() {
    let system = "<!DOCTYPE Nini SYSTEM \"library.dtd\"><Nini>".to_owned() + SEC429 + "</Nini>";
    loaded(&control(system.as_bytes()), 429);
    let public = "<!DOCTYPE Nini PUBLIC \"-//OpenSim//DTD Nini//EN\" \"library.dtd\"><Nini>"
        .to_owned()
        + SEC429
        + "</Nini>";
    loaded(&control(public.as_bytes()), 429);
    let both = "<!DOCTYPE Nini SYSTEM \"library.dtd\" [<!ENTITY e \"429\">]><Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"&e;\"/></Section></Nini>";
    assert!(
        control(both.as_bytes()).is_ok(),
        "the external id beside a subset loads"
    );
    let empty_subset = "<!DOCTYPE Nini []><Nini>".to_owned() + SEC429 + "</Nini>";
    loaded(&control(empty_subset.as_bytes()), 429);
    let comment_only = "<!DOCTYPE Nini [<!-- c -->]><Nini>".to_owned() + SEC429 + "</Nini>";
    loaded(&control(comment_only.as_bytes()), 429);
    let gt_in_value = "<!DOCTYPE Nini [<!ENTITY e \"a>b\">]><Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"&e;\"/></Section></Nini>";
    assert!(
        control(gt_in_value.as_bytes()).is_ok(),
        "a `>` inside a value is ordinary"
    );
    let hex_refs = "<!DOCTYPE Nini [<!ENTITY e \"&#x34;&#x32;&#x39;\">]><Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"&e;\"/></Section></Nini>";
    assert!(
        control(hex_refs.as_bytes()).is_ok(),
        "hex references inside a value resolve"
    );
    // "Expecting external ID, '[' or '>': the legacy quoted form is not one.
    for bad in [
        "<!DOCTYPE Nini \"library.dtd\"><Nini/>".to_owned(),
        "<!DOCTYPE Nini [<!FOO bar>]>".to_owned(),
        "<!DOCTYPE Nini [<!entity e \"429\">]>".to_owned(),
        "<!DOCTYPE Nini [<!element Nini (Section+)>]>".to_owned(),
        "<!DOCTYPE Nini [<!ENTITY e SYSTEM x>]>".to_owned(),
        "<!DOCTYPE Nini [<!ENTITY e PUBLIC \"pub\">]>".to_owned(),
        "<!DOCTYPE Nini [<!ENTITY e \"429\">junk]>".to_owned(),
    ] {
        refused(control((bad + "<Nini/>").as_bytes()));
    }
}

// ---------------------------------------------------------------------------
// The entity bounds the review asked for.
// ---------------------------------------------------------------------------

/// The pin has no entity bound; Ferroan keeps the expanded data bounded.
/// A cycle never ends, so the depth bound refuses it.
#[test]
fn an_entity_cycle_is_refused_by_the_depth_bound() {
    let doc = "<!DOCTYPE Nini [<!ENTITY a \"&a;\">]><Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"&a;\"/></Section></Nini>";
    oversized(control(doc.as_bytes()));
}

/// A deep chain loads to the bound and is refused past it.
#[test]
fn the_entity_depth_bound_holds() {
    let chain = |depth: usize| {
        let mut dtd = String::from("<!DOCTYPE Nini [");
        for i in 0..depth {
            dtd.push_str(&format!("<!ENTITY e{i} \"&e{};\">", i + 1));
        }
        dtd.push_str(&format!("<!ENTITY e{depth} \"429\">]>"));
        dtd + "<Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"&e0;\"/></Section></Nini>"
    };
    loaded(&control(chain(64).as_bytes()), 429);
    oversized(control(chain(65).as_bytes()));
}

/// The open-element depth bound: a document whose unclosed elements nest to
/// the bound loads, and one nesting past it is refused (docs/LIMITS.md,
/// `library.element-depth`). The pin's reader has no depth cap; the file-byte
/// allowance bounds the file, not the nesting, and every open element holds
/// a record far larger than the start tag that opened it.
#[test]
fn the_element_depth_bound_holds() {
    let nested = |elements: usize| {
        let mut doc =
            String::from("<Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"/>");
        for _ in 0..elements {
            doc.push_str("<a>");
        }
        for _ in 0..elements {
            doc.push_str("</a>");
        }
        doc.push_str("</Section></Nini>");
        doc
    };
    // The root and the section hold two of the depth: 62 nested elements
    // reach the bound of 64 open elements and load.
    loaded(&control(nested(62).as_bytes()), 429);
    // A 63rd element would hold 65: the file is refused.
    oversized(control(nested(63).as_bytes()));
}

/// The attribute count bound of one start tag: a tag holding exactly the
/// bound loads, and one holding one attribute more is refused
/// (docs/LIMITS.md, `library.element-attrs`). The pin's reader has no
/// cap — it loads a tag with 300 distinct attributes (probe:
/// attrs-300-distinct) — so the refusal past the bound is Ferroan's
/// documented divergence. The names are distinct because a repeated name
/// is refused as malformed however few the tag carries (probe: dup-attr).
#[test]
fn the_element_attribute_bound_holds() {
    let tagged = |attrs: usize| {
        let mut doc = String::from("<Nini");
        for i in 0..attrs {
            doc.push_str(&format!(" a{i}=\"\""));
        }
        doc.push('>');
        doc.push_str(SEC429);
        doc.push_str("</Nini>");
        doc
    };
    loaded(&control(tagged(256).as_bytes()), 429);
    oversized(control(tagged(257).as_bytes()));
}

/// The ns-declaration bound counts the declarations the open elements carry
/// together: a document declaring 64 and resolving one of them loads, and a
/// document whose open elements carry one more is refused — the bound caps
/// the per-attribute prefix-resolution walk (docs/LIMITS.md,
/// `library.ns-decls`).
#[test]
fn the_ns_declaration_bound_holds() {
    let doc = |root_decls: usize, child: &str| {
        let mut doc = String::from("<Nini");
        for i in 0..root_decls {
            doc.push_str(&format!(" xmlns:p{i:02}=\"u\""));
        }
        doc.push('>');
        doc.push_str(SEC429);
        doc.push_str(child);
        doc.push_str("</Nini>");
        doc
    };
    loaded(&control(doc(64, "<e p00:k=\"v\"/>").as_bytes()), 429);
    oversized(control(doc(64, "<e xmlns:q00=\"v\"></e>").as_bytes()));
}

/// The expansion bound counts the characters an entity contributes: a wide
/// expansion inside the bound loads, and one past it is refused.
#[test]
fn the_entity_expansion_bound_holds() {
    let wide = |references: usize| {
        format!(
            "<!DOCTYPE Nini [<!ENTITY e \"{}\">]><Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"/><Key Name=\"k\" Value=\"{}\"/></Section></Nini>",
            "x".repeat(1000),
            "&e;".repeat(references)
        )
    };
    loaded(&control(wide(2000).as_bytes()), 429);
    oversized(control(wide(3000).as_bytes()));
}

/// The stored-entity bound counts the declarations a subset holds.
#[test]
fn the_entity_count_bound_holds() {
    let declarations = |count: usize| {
        let mut dtd = String::from("<!DOCTYPE Nini [");
        for i in 0..count {
            dtd.push_str(&format!("<!ENTITY e{i} \"{i}\">"));
        }
        dtd.push_str("]>");
        dtd + "<Nini>" + SEC429 + "</Nini>"
    };
    loaded(&control(declarations(1024).as_bytes()), 429);
    oversized(control(declarations(1025).as_bytes()));
}

// ---------------------------------------------------------------------------
// FIX 3: repeated section names.
// ---------------------------------------------------------------------------

fn loaded_no_key(library: &Library) {
    assert_eq!(library.child_folders(library.root_id()).len(), 0);
    assert_eq!(library.child_items(library.root_id()).len(), 0);
}

/// probe: fix3-dup-section. Nini adds each config before it loads the
/// section's keys, so a repeated name merges an empty config into the first
/// and the later section's keys land on the discarded object: the first
/// section's 429 stands.
#[test]
fn a_repeated_section_name_keeps_the_first_section() {
    let doc = "<Nini><Section Name=\"library\"><Key Name=\"RootVersion\" Value=\"429\"/></Section><Section Name=\"library\"><Key Name=\"RootVersion\" Value=\"8\"/></Section></Nini>";
    loaded(&control(doc.as_bytes()), 429);
    let three = "<Nini><Section Name=\"library\"><Key Name=\"RootVersion\" Value=\"429\"/></Section><Section Name=\"library\"><Key Name=\"b\" Value=\"2\"/></Section><Section Name=\"library\"><Key Name=\"RootVersion\" Value=\"7\"/></Section></Nini>";
    loaded(&control(three.as_bytes()), 429);
}

/// probe: fix3-dup-section-keys. The discarded section's keys go nowhere:
/// the foldersFile of the second section does not load the folders file.
#[test]
fn a_discarded_section_loads_nothing() {
    let doc = "<Nini><Section Name=\"library\"><Key Name=\"RootVersion\" Value=\"429\"/></Section><Section Name=\"library\"><Key Name=\"foldersFile\" Value=\"folders.xml\"/></Section></Nini>";
    let folders = "<Nini><Section Name=\"Texture Library\"><Key Name=\"folderID\" Value=\"00000112-000f-0000-0000-000100bba001\"/><Key Name=\"parentFolderID\" Value=\"00000112-000f-0000-0000-000100bba000\"/><Key Name=\"name\" Value=\"Texture Library\"/></Section></Nini>";
    let result = load(&[
        ("Libraries.xml", doc.as_bytes()),
        ("folders.xml", folders.as_bytes()),
    ]);
    match &result {
        Ok(library) => {
            assert_eq!(version_of(library), 429);
            loaded_no_key(library);
        }
        Err(error) => panic!("the pinned reader loads this file; got {error}"),
    }
}

/// probe: fix3-dup-section-self-closing. An empty first section still claims
/// the name; a self-closing repeat adds nothing.
#[test]
fn an_empty_first_section_claims_its_name() {
    let doc = "<Nini><Section Name=\"library\"/><Section Name=\"library\"><Key Name=\"RootVersion\" Value=\"429\"/></Section></Nini>";
    loaded(&control(doc.as_bytes()), 1);
    let second_self_closing = "<Nini><Section Name=\"library\"><Key Name=\"RootVersion\" Value=\"429\"/></Section><Section Name=\"library\"/></Nini>";
    loaded(&control(second_self_closing.as_bytes()), 429);
}

/// probe: fix3-dup-section-case. Names compare exactly: `library` and
/// `Library` are two configs, and both apply in order.
#[test]
fn section_names_compare_exactly() {
    let doc = "<Nini><Section Name=\"library\"><Key Name=\"RootVersion\" Value=\"429\"/></Section><Section Name=\"Library\"><Key Name=\"RootVersion\" Value=\"8\"/></Section></Nini>";
    loaded(&control(doc.as_bytes()), 8);
}

/// probe: fix3-dup-section-dup-key, fix3-dup-section-missing-attr. The pin
/// still loads the keys of a discarded section and throws past its catch on
/// a repeated key or a missing attribute there; Ferroan refuses the file.
#[test]
fn a_discarded_section_is_still_validated() {
    let dup_key = "<Nini><Section Name=\"library\"><Key Name=\"a\" Value=\"1\"/></Section><Section Name=\"library\"><Key Name=\"b\" Value=\"2\"/><Key Name=\"b\" Value=\"3\"/></Section></Nini>";
    refused(control(dup_key.as_bytes()));
    let missing = "<Nini><Section Name=\"library\"><Key Name=\"a\" Value=\"1\"/></Section><Section Name=\"library\"><Key Value=\"2\"/></Section></Nini>";
    refused(control(missing.as_bytes()));
}

/// probe: fix3-dup-section (per file). The dedup is per file: a folders file
/// with two sections of one name keeps the first folder.
#[test]
fn repeated_names_are_deduplicated_per_file() {
    let folders = "<Nini><Section Name=\"Texture Library\"><Key Name=\"folderID\" Value=\"00000112-000f-0000-0000-000100bba001\"/><Key Name=\"parentFolderID\" Value=\"00000112-000f-0000-0000-000100bba000\"/><Key Name=\"name\" Value=\"first\"/></Section><Section Name=\"Texture Library\"><Key Name=\"folderID\" Value=\"00000112-000f-0000-0000-000100bba002\"/><Key Name=\"parentFolderID\" Value=\"00000112-000f-0000-0000-000100bba000\"/><Key Name=\"name\" Value=\"second\"/></Section></Nini>";
    let control_doc = "<Nini><Section Name=\"Textures Library\"><Key Name=\"foldersFile\" Value=\"folders.xml\"/></Section></Nini>";
    let result = load(&[
        ("Libraries.xml", control_doc.as_bytes()),
        ("folders.xml", folders.as_bytes()),
    ]);
    match result {
        Ok(library) => {
            let root = library.root_id();
            let folders = library.child_folders(root);
            assert_eq!(
                folders.len(),
                1,
                "the second section of one name is discarded"
            );
            assert_eq!(folders[0].name, "first");
        }
        Err(error) => panic!("the pinned reader loads this file; got {error}"),
    }
}

// ---------------------------------------------------------------------------
// FIX 4: nonregular inputs.
// ---------------------------------------------------------------------------

/// probe: fix4-fifo. `File.Exists` is true for a named pipe, so the pin goes
/// on to open it and waits; Ferroan refuses a nonregular input before the
/// open instead of blocking region startup. The watchdog keeps a regression
/// from hanging the suite: a blocked `Library::open` fails the test.
#[cfg(unix)]
#[test]
fn a_named_pipe_is_refused_without_waiting() {
    let dir = TempDir::new("fifo");
    let pipe = dir.path("pipe.xml");
    let status = std::process::Command::new("mkfifo").arg(&pipe).status();
    match status {
        Ok(status) if status.success() => {}
        _ => {
            eprintln!("mkfifo is not available; the named-pipe case was not run");
            return;
        }
    }
    let doc = "<Nini><Section Name=\"Textures Library\"><Key Name=\"foldersFile\" Value=\"pipe.xml\"/></Section></Nini>";
    fs::write(dir.path("Libraries.xml"), doc).unwrap();
    let path = dir.path("Libraries.xml");
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(Library::open(&path, "OpenSim Library"));
    });
    let result = rx
        .recv_timeout(Duration::from_secs(10))
        .unwrap_or_else(|_| panic!("blocked: Library::open did not return within 10 s; the named pipe open waits for a writer"));
    let library = result.unwrap_or_else(|error| panic!("the control file loads; got {error}"));
    assert_eq!(library.child_folders(library.root_id()).len(), 0);
}

/// probe: fix4-fifo. The control file itself, as a pipe or a symlink to one,
/// is refused before the open: `Library::open` answers `Missing` at once.
#[cfg(unix)]
#[test]
fn a_named_pipe_control_file_is_missing_at_once() {
    let dir = TempDir::new("fifo-control");
    let pipe = dir.path("pipe.xml");
    let status = std::process::Command::new("mkfifo").arg(&pipe).status();
    match status {
        Ok(status) if status.success() => {}
        _ => {
            eprintln!("mkfifo is not available; the named-pipe case was not run");
            return;
        }
    }
    std::os::unix::fs::symlink(&pipe, dir.path("link.xml")).unwrap();
    for name in ["pipe.xml", "link.xml"] {
        let path = dir.path(name);
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(Library::open(&path, "OpenSim Library"));
        });
        let result = rx
            .recv_timeout(Duration::from_secs(10))
            .unwrap_or_else(|_| {
                panic!("blocked: Library::open on {name} did not return within 10 s")
            });
        assert!(
            matches!(result, Err(LibraryError::Missing)),
            "a nonregular control file is Missing; got {result:?}"
        );
    }
}

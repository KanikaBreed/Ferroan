// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The writer against the pinned capture. `fixtures/yengine-values/cases.json`
//! holds the bytes `tools/yengine-values-oracle` wrote with the pin's
//! `SendObjValue` and `SendArrays`, and the text its `RecvArrays` printed.
//! For the cases this file builds in Rust, the writer must produce those same
//! bytes, and the reader must return the same values — or refuse them, for
//! the two cases the pin's `RecvArrays` refuses. The capture is the
//! comparison; the round trip only chains the two.
//!
//! With `FERROAN_WRITE_CASES` set to a directory, this test also writes
//! `written.json` there: the cases' name, lead count, refusal flag and hex
//! bytes, for `tools/yengine-values-oracle --receive` to hand to the pin's
//! `RecvArrays`. `cargo xtask yengine-values write-check` runs that
//! comparison.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::rc::Rc;

use ferroan_scripting::{
    ArrayData, Encode, Failure, ListData, MigrateArrays, MigrateReader, MigrateWriter,
    migrate_text, read_migrate_arrays, write_migrate_arrays,
};

const PIN: &str = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";
const RUNTIME: &str = "10.0.14";

/// One case the value oracle builds in C#, built here the same way.
struct Case {
    name: &'static str,
    /// The values `SendObjValue` wrote before `SendArrays`, on the same
    /// reference table (`ehArgs` in `MigrateOut`).
    lead: Vec<Encode>,
    /// The eleven slot arrays, in `GlobalArray::ALL` order: each slot is the
    /// field's array object, its element code and its elements.
    slots: [Option<Rc<ArrayData>>; 11],
    /// The pin's `RecvArrays` refuses these bytes; the reader must too.
    refusal: bool,
}

/// One slot's array object, the way the C# case builds the field's array.
fn array(code: &'static str, items: Vec<Encode>) -> Rc<ArrayData> {
    Rc::new(ArrayData { code, items })
}

fn all_cases() -> Vec<Case> {
    vec![
        shared(),
        empty_int_array(),
        escapes(),
        after_empty(),
        bool_in_objects(),
        null_in_list(),
        equal_strings(),
        shared_array(),
        widened_int(),
        slot_string_array(),
    ]
}

/// The oracle's `Shared`: one string and one list into the list array, the
/// object array and the string array, with the system types beside them.
fn shared() -> Case {
    let shared: Rc<str> = Rc::from("shared");
    let inner = Rc::new(ListData {
        items: vec![
            Encode::LslInt(7),
            Encode::LslFloat(1.5),
            Encode::Str(shared.clone()),
        ],
    });
    let outer = Rc::new(ListData {
        items: vec![
            Encode::List(inner),
            Encode::LslStr(Some(Rc::from("key"))),
            Encode::Vector(1.0, 2.0, 3.0),
            Encode::Rotation(0.0, 0.0, 0.0, 1.0),
        ],
    });
    Case {
        name: "shared",
        refusal: false,
        lead: vec![],
        slots: [
            None,
            Some(array("ch", vec![Encode::Char('A'), Encode::Char('é')])),
            Some(array(
                "do",
                vec![
                    Encode::Double(0.0),
                    Encode::Double(-0.0),
                    Encode::Double(1.5),
                    // .NET's `double.NaN` is 0xFFF8..., not Rust's `f64::NAN`
                    // (0x7FF8...); the capture holds the .NET bits.
                    Encode::Double(f64::from_bits(0xFFF8_0000_0000_0000)),
                    Encode::Double(f64::INFINITY),
                    Encode::Double(f64::NEG_INFINITY),
                ],
            )),
            Some(array(
                "in",
                vec![Encode::Int(i32::MIN), Encode::Int(0), Encode::Int(42)],
            )),
            Some(array(
                "li",
                vec![Encode::List(outer.clone()), Encode::List(outer.clone())],
            )),
            Some(array(
                "ob",
                vec![
                    Encode::Str(shared.clone()),
                    Encode::List(outer.clone()),
                    Encode::Float(1.5),
                    Encode::Int(42),
                    Encode::LslInt(7),
                    Encode::LslFloat(1.5),
                ],
            )),
            Some(array("ro", vec![Encode::Rotation(0.0, 0.0, 0.0, 1.0)])),
            Some(array(
                "st",
                vec![
                    Encode::Str(Rc::from("plain")),
                    Encode::Null,
                    Encode::Str(shared),
                ],
            )),
            Some(array("ve", vec![Encode::Vector(1.0, 2.0, 3.0)])),
            None,
            None,
        ],
    }
}

/// The oracle's `EmptyIntArray`: a zero-length `int[]` beside a one-element
/// string array.
fn empty_int_array() -> Case {
    Case {
        name: "empty-int-array",
        refusal: false,
        lead: vec![],
        slots: [
            None,
            None,
            None,
            Some(array("in", vec![])),
            None,
            None,
            None,
            Some(array("st", vec![Encode::Str(Rc::from("x"))])),
            None,
            None,
            None,
        ],
    }
}

/// The oracle's `Escapes`: a string with a quote, a backslash and a newline.
fn escapes() -> Case {
    Case {
        name: "escapes",
        refusal: false,
        lead: vec![],
        slots: [
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            Some(array("st", vec![Encode::Str(Rc::from("a\"b\\c\n"))])),
            None,
            None,
            None,
        ],
    }
}

/// The oracle's `AfterEmpty`: `SendObjValue(new object[0])` before the arrays,
/// then one list and its string shared between the list array and the object
/// array. The empty lead array takes reference 0, so every later `DUPREF` is
/// offset by it.
fn after_empty() -> Case {
    let shared: Rc<str> = Rc::from("s");
    let list = Rc::new(ListData {
        items: vec![Encode::LslInt(1), Encode::Str(shared.clone())],
    });
    Case {
        name: "after-empty",
        refusal: false,
        lead: vec![Encode::Array(Rc::new(ArrayData {
            code: "ob",
            items: vec![],
        }))],
        slots: [
            None,
            None,
            None,
            None,
            Some(array("li", vec![Encode::List(list.clone())])),
            Some(array("ob", vec![Encode::List(list), Encode::Str(shared)])),
            None,
            None,
            None,
            None,
            None,
        ],
    }
}

/// The oracle's `BoolInObjects`: a bool in `iarObjects`. The pin writes it;
/// `HeapTrackerObject.Size` refuses it on the read, and so does the reader.
fn bool_in_objects() -> Case {
    Case {
        name: "bool-in-objects",
        refusal: true,
        lead: vec![],
        slots: [
            None,
            None,
            None,
            None,
            None,
            Some(array("ob", vec![Encode::Bool(true)])),
            None,
            None,
            None,
            None,
            None,
        ],
    }
}

/// The oracle's `EqualStrings`: two separately allocated copies of `"x"` in
/// the string array. `migrateOutObjects` compares strings by value, so the
/// pin writes the string once and a `DUPREF` for the copy.
fn equal_strings() -> Case {
    Case {
        name: "equal-strings",
        refusal: false,
        lead: vec![],
        slots: [
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            // Two distinct allocations of equal content.
            Some(array(
                "st",
                vec![Encode::Str(Rc::from("x")), Encode::Str(Rc::from("x"))],
            )),
            None,
            None,
            None,
        ],
    }
}

/// The oracle's `SharedArray`: the same string array in the string slot and
/// inside the object array. The pin's sender emits a back-reference for the
/// string slot, and `RecvArrays` accepts it: `iarStrings` is `iarObjects[0]`.
fn shared_array() -> Case {
    let shared = array("st", vec![Encode::Str(Rc::from("x"))]);
    let objects = array("ob", vec![Encode::Array(shared.clone())]);
    Case {
        name: "shared-array",
        refusal: false,
        lead: vec![],
        slots: [
            None,
            None,
            None,
            None,
            None,
            Some(objects),
            None,
            Some(shared),
            None,
            None,
            None,
        ],
    }
}

/// The oracle's `NullInList`: a list whose data holds a null. The pin writes
/// it; `list.Size` refuses it on the read, and so does the reader.
fn null_in_list() -> Case {
    Case {
        name: "null-in-list",
        refusal: true,
        lead: vec![],
        slots: [
            None,
            None,
            None,
            None,
            Some(array(
                "li",
                vec![Encode::List(Rc::new(ListData {
                    items: vec![Encode::Null],
                }))],
            )),
            None,
            None,
            None,
            None,
            None,
            None,
        ],
    }
}

/// The oracle's `WidenedInt`: an `int[]` whose char was stored with
/// `Array.SetValue` and whose null became the default. The pin's sender
/// reads the typed array back, so the widened char leaves as the stored
/// int and the null leaves as the stored default.
fn widened_int() -> Case {
    Case {
        name: "widened-int",
        refusal: false,
        lead: vec![],
        slots: [
            None,
            None,
            None,
            Some(array("in", vec![Encode::Char('A'), Encode::Null])),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
        ],
    }
}

/// The oracle's `SlotStringArray`: a `string[]` in the objects slot. The
/// pin's `RecvArrays` casts with `(object[])recver()`
/// (`XMRInstAbstract.cs` 230) and array covariance lets the cast pass, so
/// the slot comes back as the `string[]` itself.
fn slot_string_array() -> Case {
    Case {
        name: "slot-string-array",
        refusal: false,
        lead: vec![],
        slots: [
            None,
            None,
            None,
            None,
            None,
            Some(array("st", vec![Encode::Str(Rc::from("x"))])),
            None,
            None,
            None,
            None,
            None,
        ],
    }
}

fn write_case(case: &Case) -> Vec<u8> {
    let mut writer = MigrateWriter::new();
    for value in &case.lead {
        writer.send(value).unwrap();
    }
    let slots: [Option<&Rc<ArrayData>>; 11] =
        std::array::from_fn(|index| case.slots[index].as_ref());
    writer.send_arrays(slots).unwrap();
    writer.finish()
}

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/yengine-values")
        .join(name)
}

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn decode(bytes: &[u8], lead: u64) -> Result<MigrateArrays, Failure> {
    if lead == 0 {
        return read_migrate_arrays(bytes);
    }
    let mut reader = MigrateReader::new(bytes)?;
    for _ in 0..lead {
        reader.read_value()?;
    }
    reader.read_arrays()?;
    if reader.position() != bytes.len() {
        return Err(Failure::Object("trailing".to_string()));
    }
    reader.into_arrays()
}

/// The writer's bytes are the bytes the pin's `SendObjValue` and `SendArrays`
/// wrote for the same values.
#[test]
fn written_bytes_match_the_pinned_capture() {
    let cases: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(fixture("cases.json")).unwrap()).unwrap();
    assert_eq!(cases["runtime"].as_str(), Some(RUNTIME));
    assert_eq!(cases["pin"].as_str(), Some(PIN));
    let rows = cases["cases"].as_array().unwrap();
    for case in all_cases() {
        let row = rows
            .iter()
            .find(|row| row["name"].as_str() == Some(case.name))
            .unwrap_or_else(|| panic!("fixture has no case {}", case.name));
        let written = write_case(&case);
        assert_eq!(
            to_hex(&written),
            row["bytes"].as_str().unwrap(),
            "{}",
            case.name
        );
    }
}

/// The reader returns the values that were saved: the writer's bytes decode
/// to the text the pin's `RecvArrays` printed.
#[test]
fn the_reader_returns_the_saved_values() {
    let cases: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(fixture("cases.json")).unwrap()).unwrap();
    let rows = cases["cases"].as_array().unwrap();
    for case in all_cases() {
        let row = rows
            .iter()
            .find(|row| row["name"].as_str() == Some(case.name))
            .unwrap_or_else(|| panic!("fixture has no case {}", case.name));
        let written = write_case(&case);
        let lead = u64::try_from(case.lead.len()).unwrap();
        if case.refusal {
            // The pin refused these bytes; the reader must refuse them too.
            assert!(
                row["text"].as_str().unwrap().starts_with("refused"),
                "{}",
                case.name
            );
            assert!(decode(&written, lead).is_err(), "{}", case.name);
            continue;
        }
        assert!(!row["text"].as_str().unwrap().starts_with("refused"));
        let arrays = decode(&written, lead).unwrap();
        let text = migrate_text(&arrays);
        assert_eq!(text, row["text"].as_str().unwrap(), "{}", case.name);
    }
}

/// The convenience writer and the streaming writer agree.
#[test]
fn the_convenience_writer_matches_the_streaming_one() {
    for case in all_cases() {
        if !case.lead.is_empty() {
            continue;
        }
        let slots: [Option<&Rc<ArrayData>>; 11] =
            std::array::from_fn(|index| case.slots[index].as_ref());
        let convenience = write_migrate_arrays(slots).unwrap();
        assert_eq!(convenience, write_case(&case), "{}", case.name);
    }
}

/// With `FERROAN_WRITE_CASES` set, write the cases for
/// `tools/yengine-values-oracle --receive`.
#[test]
fn written_cases_for_the_pinned_reader() {
    let Ok(dir) = std::env::var("FERROAN_WRITE_CASES") else {
        return;
    };
    let rows: Vec<serde_json::Value> = all_cases()
        .iter()
        .map(|case| {
            serde_json::json!({
                "name": case.name,
                "lead": case.lead.len(),
                "refusal": case.refusal,
                "hex": to_hex(&write_case(case)),
            })
        })
        .collect();
    let path = Path::new(&dir).join("written.json");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(&path, serde_json::to_string_pretty(&rows).unwrap() + "\n").unwrap();
}

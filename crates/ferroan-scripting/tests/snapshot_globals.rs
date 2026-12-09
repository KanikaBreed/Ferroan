// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The bytes, the compiled object and the texts come from
//! `tools/yengine-globals-oracle` on the pinned compiler, `SendArrays` and
//! `RecvArrays`. The held text is what `RecvArrays` left in the arrays at each
//! named global; the say is what the script records once those values are its
//! globals. The hand-built cases below pin the shim's own parser and writer
//! without the oracle.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use ferroan_scripting::{
    ExecError, Failure, Global, GlobalArray, MigrateArrays, SNAPSHOT_BYTES, ScriptThread, Value,
    read_header, read_migrate_arrays, snapshot_globals,
};
use sha2::{Digest, Sha256};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/yengine-globals")
        .join(name)
}

fn decode_hex(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    assert!(bytes.len().is_multiple_of(2), "odd hex length");
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.chunks(2) {
        out.push((hex_digit(pair[0]) << 4) | hex_digit(pair[1]));
    }
    out
}

fn hex_digit(byte: u8) -> u8 {
    match byte {
        b'0'..=b'9' => byte - b'0',
        b'a'..=b'f' => byte - b'a' + 10,
        b'A'..=b'F' => byte - b'A' + 10,
        _ => panic!("bad hex digit {byte}"),
    }
}

#[test]
fn a_script_reads_the_globals_the_snapshot_held() {
    let cases: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(fixture("cases.json")).unwrap()).unwrap();
    let digest: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(fixture("digest.json")).unwrap()).unwrap();
    assert_eq!(cases["runtime"].as_str(), Some("10.0.14"));
    assert_eq!(digest["runtime"].as_str(), Some("10.0.14"));
    assert_eq!(
        cases["pin"].as_str(),
        Some("7dbaf74dd6d4c520d31875b7e37a31fade29323a")
    );
    assert_eq!(cases["pin"], digest["pin"]);
    let rows = cases["cases"].as_array().unwrap();
    assert_eq!(digest["cases"].as_u64(), Some(rows.len() as u64));
    let mut joined = String::new();
    for row in rows {
        let name = row["name"].as_str().unwrap();
        let source = row["source"].as_str().unwrap();
        let held_text = row["held"].as_str().unwrap();
        let say = row["say"].as_str().unwrap();
        joined.push_str(held_text);
        joined.push('\n');
        joined.push_str(say);
        joined.push('\n');

        // The slot map the pin's compiler recorded, read back from its object.
        let object = std::fs::read(fixture("objects").join(format!("{name}.yobj"))).unwrap();
        let header = read_header(&object).unwrap_or_else(|error| panic!("{name}: {error}"));
        let globals: Vec<Global> = header.globals;

        // The arrays the pin's SendArrays wrote, read back by the codec.
        let bytes = decode_hex(row["bytes"].as_str().unwrap());
        let arrays: MigrateArrays =
            read_migrate_arrays(&bytes).unwrap_or_else(|error| panic!("{name}: {error}"));

        // Every named global holds what RecvArrays left at its slot.
        let held = parse_held(held_text);
        assert_eq!(held.len(), globals.len(), "{name}: held rows");
        for (global, expected) in globals.iter().zip(&held) {
            assert_eq!(
                expected.0, global.name,
                "{name}: held row order for {}",
                global.name
            );
            let array = GlobalArray::from_type_name(&global.type_name)
                .unwrap_or_else(|| panic!("{}: type {}", global.name, global.type_name));
            let index = usize::try_from(global.index).unwrap();
            let value = arrays
                .get(array, index)
                .unwrap_or_else(|| panic!("{}: no value at its slot", global.name));
            assert!(
                value_matches(&value, &expected.1),
                "{name}: {} holds {value:?}, the pin held {:?}",
                global.name,
                expected.1
            );
        }

        // The encoded blob carries those values, and the script reads them.
        let blob =
            snapshot_globals(&arrays, &globals).unwrap_or_else(|error| panic!("{name}: {error}"));
        let thread = ScriptThread::start().unwrap();
        let (say_record, _) = thread
            .run_snapshot_script(source.as_bytes(), &blob)
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_eq!(say_record.channel, 0, "{name}: channel");
        assert_eq!(
            String::from_utf8_lossy(&say_record.message),
            say,
            "{name}: say"
        );
    }
    let sum = Sha256::digest(joined.as_bytes());
    let hex: String = sum.iter().map(|byte| format!("{byte:02x}")).collect();
    assert_eq!(hex, digest["digest"].as_str().unwrap());
}

/// One value of the held text, as the oracle's printer wrote it.
#[derive(Debug, PartialEq)]
enum Held {
    Null,
    I32(i32),
    LslInt(i32),
    F64(u64),
    LslFloat(u64),
    F32(u32),
    Bool(bool),
    Char(char),
    Str(String),
    LslStr(Option<String>),
    Vec3([u64; 3]),
    Rot([u64; 4]),
    List(Vec<Held>),
    Array { code: String, items: Vec<Held> },
}

/// One `(name node)` line of the held text.
fn parse_held(text: &str) -> Vec<(String, Held)> {
    let mut out = Vec::new();
    for line in text.lines() {
        let space = line
            .find(' ')
            .unwrap_or_else(|| panic!("held line {line:?}"));
        let name = line[..space].to_string();
        let mut parser = Parser {
            text: &line[space + 1..],
            at: 0,
        };
        let value = parser.node(line);
        parser.finish(line);
        out.push((name, value));
    }
    out
}

struct Parser<'a> {
    text: &'a str,
    at: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<char> {
        self.text[self.at..].chars().next()
    }

    fn skip_space(&mut self) {
        while self.peek() == Some(' ') {
            self.at += 1;
        }
    }

    /// One word: up to a space, a closing parenthesis or the end. Leading
    /// spaces are skipped, so a payload token follows the kind directly.
    fn word(&mut self) -> &str {
        self.skip_space();
        let start = self.at;
        while let Some(ch) = self.peek() {
            if ch == ' ' || ch == ')' {
                break;
            }
            self.at += ch.len_utf8();
        }
        &self.text[start..self.at]
    }

    fn number<T>(&mut self, line: &str) -> T
    where
        T: std::str::FromStr,
        T::Err: std::fmt::Display,
    {
        let word = self.word().to_string();
        word.parse()
            .unwrap_or_else(|error| panic!("held number {word:?} in {line:?}: {error}"))
    }

    fn hex<T>(&mut self, line: &str) -> T
    where
        T: TryFrom<u64>,
    {
        let word = self.word().to_string();
        let value = u64::from_str_radix(&word, 16)
            .unwrap_or_else(|error| panic!("held hex {word:?} in {line:?}: {error}"));
        T::try_from(value).unwrap_or_else(|_| panic!("held hex {word:?} in {line:?} does not fit"))
    }

    fn expect(&mut self, wanted: char, line: &str) {
        assert_eq!(
            self.peek(),
            Some(wanted),
            "held line {line:?} at byte {}",
            self.at
        );
        self.at += wanted.len_utf8();
    }

    fn finish(&mut self, line: &str) {
        self.skip_space();
        assert!(
            self.at == self.text.len(),
            "held line {line:?} left {:?}",
            &self.text[self.at..]
        );
    }

    fn node(&mut self, line: &str) -> Held {
        self.skip_space();
        if self.peek() != Some('(') {
            let word = self.word().to_string();
            assert!(word == "null", "held node {word:?} in {line:?}");
            return Held::Null;
        }
        self.at += 1;
        let kind = self.word().to_string();
        let value = match kind.as_str() {
            "i32" => Held::I32(self.number(line)),
            "lslint" => Held::LslInt(self.number(line)),
            "f64" => Held::F64(self.hex(line)),
            "lslfloat" => Held::LslFloat(self.hex(line)),
            "f32" => Held::F32(self.hex(line)),
            "bool" => Held::Bool(self.number::<u8>(line) == 1),
            "char" => Held::Char(
                char::from_u32(self.hex(line)).unwrap_or_else(|| panic!("held char in {line:?}")),
            ),
            "str" => {
                let _id: usize = self.number(line);
                self.skip_space();
                Held::Str(self.quoted(line))
            }
            "lslstr" => {
                let inner = self.node(line);
                Held::LslStr(match inner {
                    Held::Null => None,
                    Held::Str(text) => Some(text),
                    _ => panic!("held lslstr payload in {line:?}"),
                })
            }
            "vec" => Held::Vec3([self.hex(line), self.hex(line), self.hex(line)]),
            "rot" => Held::Rot([
                self.hex(line),
                self.hex(line),
                self.hex(line),
                self.hex(line),
            ]),
            "list" => {
                let _id: usize = self.number(line);
                Held::List(self.sequence(line))
            }
            "arr" => {
                let _id: usize = self.number(line);
                let code = self.word().to_string();
                Held::Array {
                    code,
                    items: self.sequence(line),
                }
            }
            "ref" => panic!("held line {line:?} carries a shared reference"),
            other => panic!("held kind {other:?} in {line:?}"),
        };
        self.expect(')', line);
        value
    }

    /// The children of a list or array node, up to its closing parenthesis.
    fn sequence(&mut self, line: &str) -> Vec<Held> {
        let mut items = Vec::new();
        loop {
            self.skip_space();
            if self.peek() == Some(')') {
                return items;
            }
            items.push(self.node(line));
        }
    }

    /// The quoted string of a `str` node, with the printer's escapes undone.
    fn quoted(&mut self, line: &str) -> String {
        self.expect('"', line);
        let mut out = String::new();
        loop {
            let ch = self
                .peek()
                .unwrap_or_else(|| panic!("unterminated held string in {line:?}"));
            self.at += ch.len_utf8();
            match ch {
                '"' => return out,
                '\\' => {
                    let escape = self
                        .peek()
                        .unwrap_or_else(|| panic!("dangling escape in {line:?}"));
                    self.at += escape.len_utf8();
                    match escape {
                        '\\' => out.push('\\'),
                        '"' => out.push('"'),
                        'u' => {
                            let digits: String = self.text[self.at..self.at + 4].to_string();
                            self.at += 4;
                            let code = u32::from_str_radix(&digits, 16)
                                .unwrap_or_else(|error| panic!("held escape in {line:?}: {error}"));
                            out.push(
                                char::from_u32(code)
                                    .unwrap_or_else(|| panic!("held escape in {line:?}")),
                            );
                        }
                        other => panic!("held escape {other:?} in {line:?}"),
                    }
                }
                _ => out.push(ch),
            }
        }
    }
}

fn value_matches(value: &Value<'_>, held: &Held) -> bool {
    match (value, held) {
        (Value::Null, Held::Null) => true,
        (Value::I32(left), Held::I32(right)) => left == right,
        (Value::LslInt(left), Held::LslInt(right)) => left == right,
        (Value::F64(left), Held::F64(right)) => left == right,
        (Value::LslFloat(left), Held::LslFloat(right)) => left == right,
        (Value::F32(left), Held::F32(right)) => left == right,
        (Value::Bool(left), Held::Bool(right)) => left == right,
        (Value::Char(left), Held::Char(right)) => left == right,
        (Value::Str(left), Held::Str(right)) => *left == right.as_str(),
        (Value::LslStr(left), Held::LslStr(right)) => *left == right.as_deref(),
        (
            Value::Vector {
                x: left_x,
                y: left_y,
                z: left_z,
            },
            Held::Vec3(right),
        ) => *left_x == right[0] && *left_y == right[1] && *left_z == right[2],
        (
            Value::Rotation {
                x: left_x,
                y: left_y,
                z: left_z,
                s: left_s,
            },
            Held::Rot(right),
        ) => {
            *left_x == right[0] && *left_y == right[1] && *left_z == right[2] && *left_s == right[3]
        }
        (Value::List(left), Held::List(right)) => {
            left.len() == right.len()
                && right.iter().enumerate().all(|(index, held)| {
                    left.get(index)
                        .is_some_and(|value| value_matches(&value, held))
                })
        }
        (
            Value::Array {
                code: left_code,
                items: left,
            },
            Held::Array {
                code: right_code,
                items: right,
            },
        ) => {
            *left_code == right_code.as_str()
                && left.len() == right.len()
                && right.iter().enumerate().all(|(index, held)| {
                    left.get(index)
                        .is_some_and(|value| value_matches(&value, held))
                })
        }
        _ => false,
    }
}

// The two `key` globals carry no initializer, so the staged main gives each
// the type's default key, and the blob loads a different key into each. The
// say then reads them the way compiled LSL does: `if (gId)` compiles to
// `lsl.is_key_truthy` (LSLCompiler.cpp 924-930 at SLua a02d459a), which
// raises a type error on anything that is not a UTAG_UUID userdata
// (llsl.cpp 909-925), and `key == key` compares the interned userdata
// (llsl.cpp `push_uuid_common` 1142-1188). A load that replaced a key global
// with a plain string ends this run in an engine type error at `if (gId)`;
// a load that kept the key answers `truthy=t`, `nullish=f`, `same=1` and
// `other=0`.
const HAND_SOURCE: &[u8] = b"integer gCount = 99;\n\
float gScale = 2.5;\n\
string gLabel = \"init\";\n\
key gId;\n\
key gNull;\n\
vector gPos = <0, 0, 0>;\n\
quaternion gSpin = <0, 0, 0, 1>;\n\
list gItems = [];\n\
default {\n\
    state_entry() {\n\
        string truthy = \"f\";\n\
        if (gId) truthy = \"t\";\n\
        string nullish = \"f\";\n\
        if (gNull) nullish = \"t\";\n\
        llSay(0, \"count=\" + (string)gCount\n\
              + \";scale=\" + (string)(gScale == 1.5)\n\
              + \";label=\" + gLabel\n\
              + \";id=\" + (string)gId\n\
              + \";pos=\" + (string)(gPos == <1.5, -2.0, 0.25>)\n\
              + \";spin=\" + (string)(gSpin == <0, 0, 0.5, 0.5>)\n\
              + \";items=\" + (string)llGetListLength(gItems)\n\
              + \",\" + llList2String(gItems, 0)\n\
              + \";truthy=\" + truthy\n\
              + \";nullish=\" + nullish\n\
              + \";same=\" + (string)(gId == (key)\"00000000-ffff-ffff-ffff-000000000001\")\n\
              + \";other=\" + (string)(gId == (key)\"00000000-0000-0000-0000-000000000000\"));\n\
    }\n\
}\n";

fn hand_blob() -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&8u32.to_le_bytes());
    entry(&mut out, "_ggCount", 1, |out| {
        out.extend_from_slice(&(-5i32).to_le_bytes())
    });
    entry(&mut out, "_ggScale", 2, |out| {
        out.extend_from_slice(&1.5f32.to_bits().to_le_bytes())
    });
    entry(&mut out, "_ggLabel", 3, |out| {
        out.extend_from_slice(&6u32.to_le_bytes());
        out.extend_from_slice(b"loaded");
    });
    entry(&mut out, "_ggId", 3, |out| {
        let id = b"00000000-ffff-ffff-ffff-000000000001";
        out.extend_from_slice(&(id.len() as u32).to_le_bytes());
        out.extend_from_slice(id);
    });
    entry(&mut out, "_ggNull", 3, |out| {
        let id = b"00000000-0000-0000-0000-000000000000";
        out.extend_from_slice(&(id.len() as u32).to_le_bytes());
        out.extend_from_slice(id);
    });
    entry(&mut out, "_ggPos", 4, |out| {
        for value in [1.5f32, -2.0, 0.25] {
            out.extend_from_slice(&value.to_bits().to_le_bytes());
        }
    });
    entry(&mut out, "_ggSpin", 5, |out| {
        for value in [0.0f32, 0.0, 0.5, 0.5] {
            out.extend_from_slice(&value.to_bits().to_le_bytes());
        }
    });
    entry(&mut out, "_ggItems", 6, |out| {
        out.extend_from_slice(&2u32.to_le_bytes());
        out.push(1);
        out.extend_from_slice(&7i32.to_le_bytes());
        out.push(3);
        out.extend_from_slice(&4u32.to_le_bytes());
        out.extend_from_slice(b"text");
    });
    out
}

fn entry(out: &mut Vec<u8>, name: &str, kind: u8, payload: impl FnOnce(&mut Vec<u8>)) {
    out.extend_from_slice(&(name.len() as u16).to_le_bytes());
    out.extend_from_slice(name.as_bytes());
    out.push(kind);
    payload(out);
}

#[test]
fn a_hand_built_blob_reaches_the_globals() {
    // The initializers differ from the loaded values, so the script reads the
    // snapshot and not what the staged main initialized. The two `key` entries
    // load as keys: the `truthy` and `nullish` entries are `lsl.is_key_truthy`
    // on the loaded values, and `same` and `other` compare the loaded key with
    // a key literal through the interned userdata. A plain-string load ends
    // the run in an engine type error at `if (gId)`.
    let thread = ScriptThread::start().unwrap();
    let (say, _) = thread
        .run_snapshot_script(HAND_SOURCE, &hand_blob())
        .unwrap();
    assert_eq!(say.channel, 0);
    assert_eq!(
        String::from_utf8_lossy(&say.message),
        "count=-5;scale=1;label=loaded;id=00000000-ffff-ffff-ffff-000000000001;pos=1;spin=1;items=2,7;truthy=t;nullish=f;same=1;other=0"
    );
}

/// The pinned engine accepts arbitrary text as a key in LSL mode:
/// `luaSL_pushuuidlstring` parses the text as a UUID and, when it is not one,
/// pushes it as an uncompressed key (`llsl.cpp` 1231-1253 at SLua a02d459a —
/// "LSL mode: allow arbitrary strings as keys (uncompressed)"), and the
/// engine's own `(key)str` cast goes through the same function (`llsl.cpp`
/// 410-412). A pin snapshot can therefore legitimately carry key text that is
/// not a canonical UUID, and the load must keep it. This pins what the engine
/// does with such a key once loaded: `(string)gOdd` reads the stored text back
/// verbatim (`lsl_cast_value`'s key-to-string uncompressed branch, `llsl.cpp`
/// 480-500), `if (gOdd)` is falsy (`lsl.is_key_truthy` validates the UUID
/// shape, `llsl.cpp` 909-925), and two globals loaded with the same text are
/// equal by identity through the interning (`push_uuid_common` 1142-1196
/// interns by bytes in the uncompressed weak table). A load that replaced a
/// key global with a plain string ends this run in an engine type error at
/// `if (gOdd)`.
#[test]
fn a_non_uuid_string_loads_into_a_key_global_as_the_engine_keeps_it() {
    let source = b"key gOdd;\n\
key gOdd2;\n\
default {\n\
    state_entry() {\n\
        string truthy = \"f\";\n\
        if (gOdd) truthy = \"t\";\n\
        llSay(0, \"odd=\" + (string)gOdd\n\
              + \";truthy=\" + truthy\n\
              + \";same=\" + (string)(gOdd == gOdd2));\n\
    }\n\
}\n";
    let mut blob = Vec::new();
    blob.extend_from_slice(&2u32.to_le_bytes());
    for name in ["_ggOdd", "_ggOdd2"] {
        entry(&mut blob, name, 3, |out| {
            let text = b"not-a-uuid";
            out.extend_from_slice(&(text.len() as u32).to_le_bytes());
            out.extend_from_slice(text);
        });
    }
    let thread = ScriptThread::start().unwrap();
    let (say, _) = thread.run_snapshot_script(source, &blob).unwrap();
    assert_eq!(say.channel, 0);
    assert_eq!(
        String::from_utf8_lossy(&say.message),
        "odd=not-a-uuid;truthy=f;same=1"
    );
}

/// A null held value keeps the staged main's typed default. The pin's restore
/// path can leave null in a slot: `XMRInstCtor.cs` allocates the arrays (863),
/// restores without global initialization (`doGblInit = false` 1105) and
/// installs the decoded arrays (1116), so a stream whose slots are null
/// restores with null, and the codec decodes a null string element as
/// `Value::Null` (`store_element`: null becomes the default). The compiled
/// code cannot read nil: `if (k)` raises the `lsl.is_key_truthy` type error
/// (`llsl.cpp` 909-925), and a concat on a nil string ends the run. The shim
/// therefore keeps the staged main's value for a null entry: an unset `key`
/// reads as the engine's own default key, which is not NULL_KEY — the
/// uncompressed empty-text key (`init_default_values`' comment, builtins.cc
/// 54-55: "Default value is _not_ NULL_KEY, even though you might logically
/// think that"; the default goes through the `uuid` builtin, `lsl_key_ctor`
/// llsl.cpp 102-122, into `luaSL_pushuuidlstring` 1231-1253) — so `(string)`
/// gives "" and `if` is falsy; an unset `string` reads as "" (`getDefaultValue`
/// LSLCompiler.cpp 530). A nil write ends this run in an engine type error.
#[test]
fn a_null_entry_keeps_the_staged_main_default() {
    let source = b"key gK;\n\
string gS;\n\
default {\n\
    state_entry() {\n\
        string truthy = \"f\";\n\
        if (gK) truthy = \"t\";\n\
        llSay(0, \"k=\" + (string)gK\n\
              + \";kt=\" + truthy\n\
              + \";s=\" + gS);\n\
    }\n\
}\n";
    let mut blob = Vec::new();
    blob.extend_from_slice(&2u32.to_le_bytes());
    entry(&mut blob, "_ggK", 0, |_| {});
    entry(&mut blob, "_ggS", 0, |_| {});
    let thread = ScriptThread::start().unwrap();
    let (say, _) = thread.run_snapshot_script(source, &blob).unwrap();
    assert_eq!(say.channel, 0);
    assert_eq!(String::from_utf8_lossy(&say.message), "k=;kt=f;s=");
}

#[test]
fn a_truncated_blob_is_refused() {
    let blob = hand_blob();
    let blob = &blob[..blob.len() - 2];
    let thread = ScriptThread::start().unwrap();
    let error = thread.run_snapshot_script(HAND_SOURCE, blob).unwrap_err();
    assert!(
        error.to_string().contains("malformed"),
        "unexpected error: {error}"
    );
}

#[test]
fn an_unknown_kind_is_refused() {
    let mut blob = hand_blob();
    // The first entry's kind byte: the count, the name length and its bytes.
    blob[4 + 2 + 8] = 99;
    let thread = ScriptThread::start().unwrap();
    let error = thread.run_snapshot_script(HAND_SOURCE, &blob).unwrap_err();
    assert!(
        error.to_string().contains("malformed"),
        "unexpected error: {error}"
    );
}

#[test]
fn a_count_past_the_bytes_is_refused() {
    let mut blob = hand_blob();
    blob[..4].copy_from_slice(&99u32.to_le_bytes());
    let thread = ScriptThread::start().unwrap();
    let error = thread.run_snapshot_script(HAND_SOURCE, &blob).unwrap_err();
    assert!(
        error.to_string().contains("malformed"),
        "unexpected error: {error}"
    );
}

/// A name carrying an embedded NUL: `lua_setglobal` takes a C string, so the
/// global would be written under the name up to the NUL — a different global
/// than the blob names — and the script would read a stale or nil value with
/// no error. The parse refuses the blob instead. A header name is
/// length-prefixed and UTF-8 checked, so a crafted object file's global names
/// can carry the NUL through the slot map to the encoder's verbatim copy.
#[test]
fn a_nul_in_a_global_name_is_refused() {
    let mut blob = Vec::new();
    blob.extend_from_slice(&1u32.to_le_bytes()); // one entry
    blob.extend_from_slice(&5u16.to_le_bytes()); // name length
    blob.extend_from_slice(b"_gg\0x"); // the name, NUL and all
    blob.push(1); // kind integer
    blob.extend_from_slice(&(-5i32).to_le_bytes());
    let thread = ScriptThread::start().unwrap();
    let error = thread.run_snapshot_script(HAND_SOURCE, &blob).unwrap_err();
    assert!(
        error.to_string().contains("malformed"),
        "a NUL name should be refused, got {error}"
    );
}

/// The refusal readouts of one limit id, counted from the diag metrics.
fn refuse_hits(id: &str) -> u64 {
    let prefix = format!("ferroan_limit_hits_total{{limit=\"{id}\",action=\"refuse\"}} ");
    ferroan_diag::metrics()
        .lines()
        .find_map(|line| line.strip_prefix(&prefix))
        .and_then(|count| count.trim().parse().ok())
        .unwrap_or(0)
}

/// The migration stream of `count` integer globals: the `iarIntegers` slot
/// holds an `in` array of `count` `SYSINT` values, the other ten slots null.
fn integer_stream(count: usize) -> Vec<u8> {
    let mut out = vec![0u8; 3]; // arrays, chars, floats: null
    out.push(9); // TAG_SYSARRAY
    out.extend_from_slice(&[2, b'i', b'n']); // the seven-bit length 2, then "in"
    out.extend_from_slice(&(count as u32).to_le_bytes());
    for index in 0..count {
        out.push(12); // TAG_SYSINT
        out.extend_from_slice(&i32::try_from(index).expect("index").to_le_bytes());
    }
    out.extend_from_slice(&[0u8; 7]); // lists through sdt-interfaces: null
    out
}

/// The migration stream whose decoded lists share references: 22 entries of
/// the `iarLists` slot, entries 0-20 the lists L0..L20 with each
/// `L_k = [L_(k-1), L_(k-1)]` and L0 empty, and entry 21 sharing L20. The
/// reader pushes the nodes in order: the `li` array is 0, L0 is 1, its empty
/// Data array is 2, and each L_k (k >= 1) is 2k+1 with its Data at 2k+2, so
/// L20 is 41. The whole stream is 412 bytes; the encoding inlines every
/// shared reference into 10,485,768 bytes.
fn shared_list_stream() -> Vec<u8> {
    let mut out = vec![0u8; 4]; // arrays through integers: null
    out.push(9); // TAG_SYSARRAY
    out.extend_from_slice(&[2, b'l', b'i']); // the seven-bit length 2, then "li"
    out.extend_from_slice(&22u32.to_le_bytes());
    // L0: an empty list. Its Data array is a zero-length "ob" array, which
    // is null on the wire.
    out.push(5); // TAG_LSLLIST
    out.push(9); // TAG_SYSARRAY
    out.extend_from_slice(&[2, b'o', b'b']);
    out.extend_from_slice(&0u32.to_le_bytes());
    // L1..L20: [DUPREF L_(k-1), DUPREF L_(k-1)].
    for list in 1..=20u32 {
        out.push(5); // TAG_LSLLIST
        out.push(9); // TAG_SYSARRAY
        out.extend_from_slice(&[2, b'o', b'b']);
        out.extend_from_slice(&2u32.to_le_bytes());
        let previous = 2 * list - 1; // L_(k-1), node 2(k-1)+1
        for _ in 0..2 {
            out.push(15); // TAG_DUPREF
            out.extend_from_slice(&previous.to_le_bytes());
        }
    }
    // Entry 21 shares L20, node 41.
    out.push(15); // TAG_DUPREF
    out.extend_from_slice(&41u32.to_le_bytes());
    out.extend_from_slice(&[0u8; 6]); // objects through sdt-interfaces: null
    out
}

/// A blob of exactly [`SNAPSHOT_BYTES`]: the count and 42,799 entries of 196
/// bytes each. Every entry is an integer under the same 189-byte name, so the
/// shim parses it, writes 42,799 integers into one global and the script runs.
/// Nulls would not do: write_globals skips a null to keep the staged main's
/// typed default, so a null-only blob reaches the cap without exercising the
/// write path at all.
fn at_cap_blob() -> Vec<u8> {
    let name = format!("_g{}", "x".repeat(187));
    assert_eq!(name.len(), 189);
    let mut out = Vec::with_capacity(usize::try_from(SNAPSHOT_BYTES).expect("cap"));
    out.extend_from_slice(&42_799u32.to_le_bytes());
    for _ in 0..42_799 {
        out.extend_from_slice(&189u16.to_le_bytes());
        out.extend_from_slice(name.as_bytes());
        out.push(1); // kind integer
        out.extend_from_slice(&7i32.to_le_bytes());
    }
    assert_eq!(
        out.len(),
        usize::try_from(SNAPSHOT_BYTES).expect("cap"),
        "the entries fill the cap exactly"
    );
    out
}

/// The byte cap on both paths, at the cap and one past it, in one test so
/// the refusal counters are read between steps no other test touches.
#[test]
fn the_snapshot_byte_cap_holds_at_the_cap_and_one_past_it() {
    let cap = usize::try_from(SNAPSHOT_BYTES).expect("cap");
    let source = b"default {\n    state_entry() {\n        llSay(0, \"loaded\");\n    }\n}\n";
    let thread = ScriptThread::start().unwrap();
    let before = refuse_hits(ferroan_diag::SCRIPT_SNAPSHOT_BYTES);

    // One past, on the call: the length check refuses before the buffers are
    // copied, and the refusal is reported as script.snapshot-bytes.
    let over = vec![0u8; cap + 1];
    let error = thread.run_snapshot_script(source, &over).unwrap_err();
    assert!(
        matches!(error, ExecError::Snapshot),
        "the byte cap should refuse one past it, got {error}"
    );
    assert_eq!(
        refuse_hits(ferroan_diag::SCRIPT_SNAPSHOT_BYTES),
        before + 1,
        "the refusal should be reported as script.snapshot-bytes"
    );

    // At the cap, on the call: the byte cap lets the blob through and the
    // whole path runs. No script.snapshot-bytes refusal is recorded.
    let at = at_cap_blob();
    let (say, _) = thread
        .run_snapshot_script(source, &at)
        .unwrap_or_else(|error| panic!("the cap should hold at the cap, got {error}"));
    assert_eq!(String::from_utf8_lossy(&say.message), "loaded");
    assert_eq!(
        refuse_hits(ferroan_diag::SCRIPT_SNAPSHOT_BYTES),
        before + 1,
        "a blob at the cap is not refused for the byte bound"
    );

    // The encoder, at the cap: 889 integer globals with 9,427-char names
    // encode to exactly SNAPSHOT_BYTES.
    let arrays = read_migrate_arrays(&integer_stream(889)).expect("integer stream");
    let mut globals: Vec<Global> = Vec::new();
    for index in 0..889u32 {
        let mut name = format!("g{index}");
        name.push_str(&"x".repeat(9_427 - name.len()));
        globals.push(Global {
            name,
            type_name: "iarIntegers".to_string(),
            index: i32::try_from(index).expect("index"),
        });
    }
    let blob = snapshot_globals(&arrays, &globals).expect("the cap should hold at the cap exactly");
    assert_eq!(blob.len(), cap, "the encoded blob fills the cap exactly");
    assert_eq!(
        refuse_hits(ferroan_diag::SCRIPT_SNAPSHOT_BYTES),
        before + 1,
        "an encoding at the cap is not refused"
    );

    // One past, on the encoder: the last name carries one more byte, and the
    // append that would carry the blob past the bound is refused.
    let mut over_globals = globals;
    over_globals[888].name.push('y');
    let error = snapshot_globals(&arrays, &over_globals).unwrap_err();
    assert!(
        matches!(error, Failure::Limit { id } if id == ferroan_diag::SCRIPT_SNAPSHOT_BYTES),
        "the encoder should refuse one past the cap, got {error}"
    );
    assert_eq!(
        refuse_hits(ferroan_diag::SCRIPT_SNAPSHOT_BYTES),
        before + 2,
        "the encoder's refusal should be reported as script.snapshot-bytes"
    );

    // The shared-reference graph: the 412-byte stream decodes to a list
    // whose two children are the same node, and the encoding inlines it to
    // 10,485,768 bytes. The cap refuses the append that would cross 8 MiB,
    // so the encoder stops near the bound instead of building the whole
    // inlined blob.
    let stream = shared_list_stream();
    assert_eq!(stream.len(), 412, "the stream stays small");
    let arrays = read_migrate_arrays(&stream).expect("shared stream");
    let value = arrays
        .get(GlobalArray::Lists, 21)
        .expect("the shared list at its slot");
    let Value::List(items) = &value else {
        panic!("the slot should hold a list, got {value:?}");
    };
    assert_eq!(items.len(), 2, "the list holds two references");
    assert_eq!(
        items.get(0),
        items.get(1),
        "the two children should be the same list node"
    );
    let globals = [Global {
        name: "gDeep".to_string(),
        type_name: "iarLists".to_string(),
        index: 21,
    }];
    let error = snapshot_globals(&arrays, &globals).unwrap_err();
    assert!(
        matches!(error, Failure::Limit { id } if id == ferroan_diag::SCRIPT_SNAPSHOT_BYTES),
        "the inlined blob is past the cap, got {error}"
    );
    assert_eq!(
        refuse_hits(ferroan_diag::SCRIPT_SNAPSHOT_BYTES),
        before + 3,
        "the inlined refusal should be reported as script.snapshot-bytes"
    );
}

/// The migration stream whose one list holds a null LSL string: the empty
/// `"ch"` array in the chars slot consumes ident 0, and the list's Data
/// element is an `LSLSTR` wrapping a `DUPREF` onto it, which the codec reads
/// as `LslStr(None)`. The list walk accepts it, and the encoder refuses it.
fn null_lsl_string_stream() -> Vec<u8> {
    let mut out = vec![0u8]; // arrays: null
    // chars: a zero-length "ch" array, which is null on the wire and takes
    // the ident the DUPREF below resolves to.
    out.extend_from_slice(&[9, 2, b'c', b'h', 0, 0, 0, 0]);
    out.extend_from_slice(&[0u8; 2]); // floats, integers: null
    // lists: one list whose Data is a one-element "ob" array holding
    // LSLSTR(DUPREF 0).
    out.extend_from_slice(&[9, 2, b'l', b'i', 1, 0, 0, 0]);
    out.push(5); // TAG_LSLLIST
    out.extend_from_slice(&[9, 2, b'o', b'b', 1, 0, 0, 0]);
    out.extend_from_slice(&[7, 15, 0, 0, 0, 0]); // LSLSTR + DUPREF 0
    out.extend_from_slice(&[0u8; 6]); // objects through sdt-interfaces: null
    out
}

/// The guards a decoded stream can reach, and the shim's own depth bound.
/// The encoder's `Bool`, `Char` and `Array` arms and its `MAX_DEPTH` are
/// defensive only: the codec's element storage and list walk refuse those
/// values before they decode, and its depth walk bounds list paths to 64, so
/// no stream can place them where the encoder would see them.
#[test]
fn the_reachable_snapshot_guards_refuse_with_their_own_messages() {
    // A null LSL string inside a list: the encoder refuses it.
    let arrays = read_migrate_arrays(&null_lsl_string_stream()).expect("null string stream");
    let globals = [Global {
        name: "gList".to_string(),
        type_name: "iarLists".to_string(),
        index: 0,
    }];
    let error = snapshot_globals(&arrays, &globals).unwrap_err();
    assert!(
        matches!(error, Failure::Object(ref message) if *message == "null LSL string"),
        "the null LSL string should be refused, got {error}"
    );

    // A global outside the six ordinary arrays: the type is refused before
    // any value is read.
    let arrays = read_migrate_arrays(&integer_stream(1)).expect("integer stream");
    for type_name in ["iarChars", "iarObjects", "banana"] {
        let globals = [Global {
            name: "gX".to_string(),
            type_name: type_name.to_string(),
            index: 0,
        }];
        let wanted = format!("global type {type_name}");
        let error = snapshot_globals(&arrays, &globals).unwrap_err();
        assert!(
            matches!(error, Failure::Object(ref message) if *message == wanted),
            "the type {type_name} should be refused, got {error}"
        );
    }

    // A blob nested past the shim's depth bound: the shim's parser refuses a
    // value deeper than 64 list levels, and the run reports the refusal on
    // script.snapshot-depth with the depth the blob nested to. The blob is
    // otherwise well formed — every list has its one item and the innermost
    // list holds a null — so the refusal is the depth bound and not a
    // truncated tail.
    let mut blob = Vec::new();
    blob.extend_from_slice(&1u32.to_le_bytes());
    blob.extend_from_slice(&3u16.to_le_bytes());
    blob.extend_from_slice(b"_gd");
    for _ in 0..66 {
        blob.push(6); // kind list
        blob.extend_from_slice(&1u32.to_le_bytes());
    }
    blob.push(0); // the innermost list's null item
    let source = b"default {\n    state_entry() {\n        llSay(0, \"loaded\");\n    }\n}\n";
    let thread = ScriptThread::start().unwrap();
    let before_depth = refuse_hits(ferroan_diag::SCRIPT_SNAPSHOT_DEPTH);
    let error = thread.run_snapshot_script(source, &blob).unwrap_err();
    assert!(
        matches!(error, ExecError::SnapshotDepth),
        "the deep blob should be refused by the depth bound, got {error}"
    );
    assert_eq!(
        refuse_hits(ferroan_diag::SCRIPT_SNAPSHOT_DEPTH),
        before_depth + 1,
        "the refusal should be reported as script.snapshot-depth"
    );

    // One level fewer — 65 nested lists, the deepest well formed shape, with
    // the innermost list empty — parses and runs.
    let mut blob = Vec::new();
    blob.extend_from_slice(&1u32.to_le_bytes());
    blob.extend_from_slice(&3u16.to_le_bytes());
    blob.extend_from_slice(b"_gd");
    for _ in 0..64 {
        blob.push(6); // kind list
        blob.extend_from_slice(&1u32.to_le_bytes());
    }
    blob.push(6); // the 65th list
    blob.extend_from_slice(&0u32.to_le_bytes()); // empty
    let (say, _) = thread
        .run_snapshot_script(source, &blob)
        .unwrap_or_else(|error| panic!("65 levels should parse, got {error}"));
    assert_eq!(String::from_utf8_lossy(&say.message), "loaded");
}

/// The shim's element budget, on both charge sites: a list whose 8,000,000
/// null items charge 8,000,000 x sizeof(ParsedValue), and a blob of
/// 1,400,000 entries charging 1,400,000 x sizeof(ParsedGlobal). The counts
/// cross the 64 MiB budget for any plausible size of those structs — any
/// sizeof(ParsedValue) of nine bytes or more, any sizeof(ParsedGlobal) of
/// 48 or more, well under what the three real standard libraries produce
/// (libc++ 72/96, libstdc++ 80/112, MSVC 72/104) — rather than being tuned
/// to the sizes this platform's library happens to give. Both blobs stay
/// under the byte cap, so the byte-cap check cannot refuse first. Each
/// refusal is reported on script.snapshot-parse-bytes with the charge the
/// parse would have taken.
#[test]
fn the_shim_refuses_element_counts_that_would_cross_the_parse_budget() {
    let source = b"default {\n    state_entry() {\n        llSay(0, \"loaded\");\n    }\n}\n";
    let thread = ScriptThread::start().unwrap();
    let cap = usize::try_from(SNAPSHOT_BYTES).expect("cap");

    // A list: 8,000,000 null items are one byte each in the blob but a whole
    // ParsedValue each in memory, and the charge crosses the budget for any
    // plausible sizeof(ParsedValue).
    let mut blob = Vec::new();
    blob.extend_from_slice(&1u32.to_le_bytes());
    blob.extend_from_slice(&3u16.to_le_bytes());
    blob.extend_from_slice(b"_gd");
    blob.push(6); // kind list
    blob.extend_from_slice(&8_000_000u32.to_le_bytes());
    blob.extend_from_slice(&vec![0u8; 8_000_000]); // 8,000,000 null items
    assert!(blob.len() < cap, "the blob stays under the byte cap");
    let before = refuse_hits(ferroan_diag::SCRIPT_SNAPSHOT_PARSE_BYTES);
    let error = thread.run_snapshot_script(source, &blob).unwrap_err();
    assert!(
        matches!(error, ExecError::SnapshotParse),
        "the budget should refuse the list, got {error}"
    );
    assert_eq!(
        refuse_hits(ferroan_diag::SCRIPT_SNAPSHOT_PARSE_BYTES),
        before + 1,
        "the refusal should be reported as script.snapshot-parse-bytes"
    );

    // An entry count: 1,400,000 null entries of four bytes each stay under
    // the byte cap, but the entries alone charge past the budget for any
    // plausible sizeof(ParsedGlobal).
    let mut blob = Vec::new();
    blob.extend_from_slice(&1_400_000u32.to_le_bytes());
    for _ in 0..1_400_000 {
        blob.extend_from_slice(&1u16.to_le_bytes());
        blob.push(b'a');
        blob.push(0); // kind null
    }
    assert!(blob.len() < cap, "the blob stays under the byte cap");
    let before = refuse_hits(ferroan_diag::SCRIPT_SNAPSHOT_PARSE_BYTES);
    let error = thread.run_snapshot_script(source, &blob).unwrap_err();
    assert!(
        matches!(error, ExecError::SnapshotParse),
        "the budget should refuse the entry count, got {error}"
    );
    assert_eq!(
        refuse_hits(ferroan_diag::SCRIPT_SNAPSHOT_PARSE_BYTES),
        before + 1,
        "the refusal should be reported as script.snapshot-parse-bytes"
    );
}

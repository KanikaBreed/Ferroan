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
    Global, GlobalArray, MigrateArrays, ScriptThread, Value, read_header, read_migrate_arrays,
    snapshot_globals,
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

const HAND_SOURCE: &[u8] = b"integer gCount = 99;\n\
float gScale = 2.5;\n\
string gLabel = \"init\";\n\
key gId;\n\
vector gPos = <0, 0, 0>;\n\
quaternion gSpin = <0, 0, 0, 1>;\n\
list gItems = [];\n\
default {\n\
    state_entry() {\n\
        llSay(0, \"count=\" + (string)gCount\n\
              + \";scale=\" + (string)(gScale == 1.5)\n\
              + \";label=\" + gLabel\n\
              + \";id=\" + (string)gId\n\
              + \";pos=\" + (string)(gPos == <1.5, -2.0, 0.25>)\n\
              + \";spin=\" + (string)(gSpin == <0, 0, 0.5, 0.5>)\n\
              + \";items=\" + (string)llGetListLength(gItems)\n\
              + \",\" + llList2String(gItems, 0));\n\
    }\n\
}\n";

fn hand_blob() -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&7u32.to_le_bytes());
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
    // snapshot and not what the staged main initialized.
    let thread = ScriptThread::start().unwrap();
    let (say, _) = thread
        .run_snapshot_script(HAND_SOURCE, &hand_blob())
        .unwrap();
    assert_eq!(say.channel, 0);
    assert_eq!(
        String::from_utf8_lossy(&say.message),
        "count=-5;scale=1;label=loaded;id=00000000-ffff-ffff-ffff-000000000001;pos=1;spin=1;items=2,7"
    );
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

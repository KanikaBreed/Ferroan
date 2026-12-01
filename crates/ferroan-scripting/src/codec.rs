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
//   Source/OpenSim.Region.ScriptEngine.YEngine/XMRInstAbstract.cs
//     SendArrays, SendObjValue, RecvObjValue and SysType2String
//   OpenSim-NGC/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! The eleven global arrays `SendArrays` writes.
//!
//! `RecvObjValue` is the reader. A length-zero array is null. A `DUPREF`
//! while a list is still on the placeholder is null. A `DUPREF` to an array
//! already entered sees that array, including an element that points at the
//! array being read. The same list or string later in the stream is that
//! earlier value.

use std::collections::HashMap;

use ferroan_diag::{
    Kind, YENGINE_MIGRATE_BYTES, YENGINE_MIGRATE_DEPTH, YENGINE_MIGRATE_ITEMS,
    YENGINE_MIGRATE_STRING, refuse,
};

use crate::error::Failure;

/// Most bytes `read_migrate_arrays` will accept. `SendArrays` has no cap.
pub const MIGRATE_BYTES: u64 = 8 * 1024 * 1024;

/// Most values, including one array's elements. An `int` length has no cap.
pub const MIGRATE_ITEMS: u64 = 65_536;

/// Most nested lists and arrays. The outermost container is depth 1.
pub const MIGRATE_DEPTH: u64 = 64;

/// Most bytes in one migration string. `ReadString` has no cap.
pub const MIGRATE_STRING: u64 = 1024 * 1024;

const TAG_NULL: u8 = 0;
const TAG_LSLFLOAT: u8 = 2;
const TAG_LSLINT: u8 = 3;
const TAG_LSLKEY: u8 = 4;
const TAG_LSLLIST: u8 = 5;
const TAG_LSLROT: u8 = 6;
const TAG_LSLSTR: u8 = 7;
const TAG_LSLVEC: u8 = 8;
const TAG_SYSARRAY: u8 = 9;
const TAG_SYSDOUB: u8 = 10;
const TAG_SYSFLOAT: u8 = 11;
const TAG_SYSINT: u8 = 12;
const TAG_SYSSTR: u8 = 13;
const TAG_DUPREF: u8 = 15;
const TAG_SYSBOOL: u8 = 16;
const TAG_SYSCHAR: u8 = 20;

const SLOTS: [&str; 11] = [
    "arrays",
    "chars",
    "floats",
    "integers",
    "lists",
    "objects",
    "rotations",
    "strings",
    "vectors",
    "sdt-objects",
    "sdt-interfaces",
];

#[derive(Clone)]
enum Slot {
    Null,
    I32(i32),
    F64(u64),
    F32(u32),
    Bool(bool),
    Char(u32),
    LslStr(Box<Slot>),
    Vec3(u64, u64, u64),
    Rot(u64, u64, u64, u64),
    Ref(usize),
}

enum Node {
    /// A list ident is null until its elements have been stored.
    PendingList,
    /// An array ident is the array itself while its elements are read.
    PendingArray,
    Empty,
    String(String),
    List(Vec<Slot>),
    Array {
        code: String,
        items: Vec<Slot>,
    },
}

/// The eleven arrays, in `SendArrays` order.
pub struct MigrateArrays {
    slots: [Slot; 11],
    nodes: Vec<Node>,
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
    nodes: Vec<Node>,
    items: u64,
    depth: u64,
}

/// Read one `SendArrays` blob.
///
/// # Errors
///
/// Returns [`Failure::Limit`] when a Ferroan bound trips, and
/// [`Failure::Object`] when the bytes are not a value stream this reader
/// accepts.
pub fn read_migrate_arrays(bytes: &[u8]) -> Result<MigrateArrays, Failure> {
    let len = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if len > MIGRATE_BYTES {
        refuse(
            YENGINE_MIGRATE_BYTES,
            Kind::Hard,
            MIGRATE_BYTES,
            len,
            "yengine.migrate",
        );
        return Err(Failure::Limit {
            id: YENGINE_MIGRATE_BYTES,
        });
    }
    let mut reader = Reader {
        bytes,
        at: 0,
        nodes: Vec::new(),
        items: 0,
        depth: 0,
    };
    let mut slots: [Slot; 11] = std::array::from_fn(|_| Slot::Null);
    for slot in &mut slots {
        *slot = reader.read_value()?;
    }
    if reader.at != reader.bytes.len() {
        return Err(Failure::Object("trailing".to_string()));
    }
    Ok(MigrateArrays {
        slots,
        nodes: reader.nodes,
    })
}

/// The text the value oracle writes for one blob.
#[must_use]
pub fn migrate_text(arrays: &MigrateArrays) -> String {
    let mut seen = HashMap::new();
    let mut next = 0u32;
    let mut out = String::new();
    for (name, slot) in SLOTS.iter().zip(arrays.slots.iter()) {
        out.push_str(name);
        out.push(' ');
        show_slot(&arrays.nodes, slot, &mut seen, &mut next, &mut out);
        out.push('\n');
    }
    out
}

impl Reader<'_> {
    fn read_value(&mut self) -> Result<Slot, Failure> {
        self.bump_items()?;
        match self.byte()? {
            TAG_NULL => Ok(Slot::Null),
            TAG_LSLFLOAT => Ok(Slot::F64(self.f64_bits()?)),
            TAG_LSLINT => Ok(Slot::I32(self.i32()?)),
            TAG_LSLKEY | TAG_LSLSTR => {
                let inner = self.read_value()?;
                Ok(Slot::LslStr(Box::new(inner)))
            }
            TAG_LSLLIST => self.read_list(),
            TAG_LSLROT => Ok(Slot::Rot(
                self.f64_bits()?,
                self.f64_bits()?,
                self.f64_bits()?,
                self.f64_bits()?,
            )),
            TAG_LSLVEC => Ok(Slot::Vec3(
                self.f64_bits()?,
                self.f64_bits()?,
                self.f64_bits()?,
            )),
            TAG_SYSARRAY => self.read_array(),
            TAG_SYSDOUB => Ok(Slot::F64(self.f64_bits()?)),
            TAG_SYSFLOAT => Ok(Slot::F32(self.f32_bits()?)),
            TAG_SYSINT => Ok(Slot::I32(self.i32()?)),
            TAG_SYSSTR => self.read_string_node(),
            TAG_DUPREF => self.read_dup(),
            TAG_SYSBOOL => Ok(Slot::Bool(self.byte()? != 0)),
            TAG_SYSCHAR => Ok(Slot::Char(u32::from(self.utf8_char()?))),
            tag => Err(Failure::Object(format!("tag {tag}"))),
        }
    }

    fn read_list(&mut self) -> Result<Slot, Failure> {
        self.enter()?;
        let read = self.read_list_body();
        self.leave();
        read
    }

    fn read_list_body(&mut self) -> Result<Slot, Failure> {
        let id = self.nodes.len();
        self.nodes.push(Node::PendingList);
        let inner = self.read_value()?;
        let items = list_items(&self.nodes, inner)?;
        match self.nodes.get_mut(id) {
            Some(node) => *node = Node::List(items),
            None => return Err(Failure::Object("list".to_string())),
        }
        Ok(Slot::Ref(id))
    }

    fn read_array(&mut self) -> Result<Slot, Failure> {
        self.enter()?;
        let read = self.read_array_body();
        self.leave();
        read
    }

    fn read_array_body(&mut self) -> Result<Slot, Failure> {
        let code = self.dotnet_string()?;
        let length = self.i32()?;
        if length < 0 {
            return Err(Failure::Object("array length".to_string()));
        }
        let length_u = u64::from(u32::try_from(length).unwrap_or(u32::MAX));
        if length == 0 {
            self.nodes.push(Node::Empty);
            return Ok(Slot::Null);
        }
        let room = MIGRATE_ITEMS.saturating_sub(self.items);
        if length_u > room {
            let observed = self.items.saturating_add(length_u);
            refuse(
                YENGINE_MIGRATE_ITEMS,
                Kind::Hard,
                MIGRATE_ITEMS,
                observed,
                "yengine.migrate",
            );
            return Err(Failure::Limit {
                id: YENGINE_MIGRATE_ITEMS,
            });
        }
        let Ok(count) = usize::try_from(length) else {
            return Err(Failure::Object("array length".to_string()));
        };
        let id = self.nodes.len();
        self.nodes.push(Node::PendingArray);
        let mut items = Vec::with_capacity(count);
        for _ in 0..count {
            items.push(self.read_value()?);
        }
        match self.nodes.get_mut(id) {
            Some(node) => {
                *node = Node::Array { code, items };
            }
            None => return Err(Failure::Object("array".to_string())),
        }
        Ok(Slot::Ref(id))
    }

    fn read_string_node(&mut self) -> Result<Slot, Failure> {
        let text = self.dotnet_string()?;
        let id = self.nodes.len();
        self.nodes.push(Node::String(text));
        Ok(Slot::Ref(id))
    }

    fn read_dup(&mut self) -> Result<Slot, Failure> {
        let ident = self.i32()?;
        let Ok(index) = usize::try_from(ident) else {
            return Err(Failure::Object("reference".to_string()));
        };
        match self.nodes.get(index) {
            Some(Node::PendingList | Node::Empty) => Ok(Slot::Null),
            Some(Node::PendingArray | Node::String(_) | Node::List(_) | Node::Array { .. }) => {
                Ok(Slot::Ref(index))
            }
            None => Err(Failure::Object("reference".to_string())),
        }
    }

    fn bump_items(&mut self) -> Result<(), Failure> {
        self.items = self.items.saturating_add(1);
        if self.items > MIGRATE_ITEMS {
            refuse(
                YENGINE_MIGRATE_ITEMS,
                Kind::Hard,
                MIGRATE_ITEMS,
                self.items,
                "yengine.migrate",
            );
            return Err(Failure::Limit {
                id: YENGINE_MIGRATE_ITEMS,
            });
        }
        Ok(())
    }

    fn enter(&mut self) -> Result<(), Failure> {
        self.depth = self.depth.saturating_add(1);
        if self.depth > MIGRATE_DEPTH {
            refuse(
                YENGINE_MIGRATE_DEPTH,
                Kind::Hard,
                MIGRATE_DEPTH,
                self.depth,
                "yengine.migrate",
            );
            return Err(Failure::Limit {
                id: YENGINE_MIGRATE_DEPTH,
            });
        }
        Ok(())
    }

    fn leave(&mut self) {
        self.depth = self.depth.saturating_sub(1);
    }

    fn dotnet_string(&mut self) -> Result<String, Failure> {
        let len = self.seven_bit()?;
        if len > MIGRATE_STRING {
            refuse(
                YENGINE_MIGRATE_STRING,
                Kind::Hard,
                MIGRATE_STRING,
                len,
                "yengine.migrate",
            );
            return Err(Failure::Limit {
                id: YENGINE_MIGRATE_STRING,
            });
        }
        let Ok(count) = usize::try_from(len) else {
            return Err(Failure::Object("string length".to_string()));
        };
        let raw = self.take(count)?;
        String::from_utf8(raw.to_vec()).map_err(|_| Failure::Object("string".to_string()))
    }

    fn seven_bit(&mut self) -> Result<u64, Failure> {
        let mut result: u32 = 0;
        for shift in (0..28).step_by(7) {
            let byte = self.byte()?;
            result |= u32::from(byte & 0x7f) << shift;
            if byte <= 0x7f {
                return Ok(u64::from(result));
            }
        }
        let byte = self.byte()?;
        if byte > 0b_1111 {
            return Err(Failure::Object("string length".to_string()));
        }
        result |= u32::from(byte) << 28;
        Ok(u64::from(result))
    }

    fn utf8_char(&mut self) -> Result<char, Failure> {
        if self.remaining() == 0 {
            return Err(Failure::Object("truncated".to_string()));
        }
        let width = utf8_char_width(self.bytes[self.at]);
        if width == 0 || self.remaining() < width {
            return Err(Failure::Object("truncated".to_string()));
        }
        let raw = self.take(width)?;
        let text = std::str::from_utf8(raw).map_err(|_| Failure::Object("string".to_string()))?;
        let mut chars = text.chars();
        let Some(ch) = chars.next() else {
            return Err(Failure::Object("string".to_string()));
        };
        if chars.next().is_some() {
            return Err(Failure::Object("string".to_string()));
        }
        Ok(ch)
    }

    fn f64_bits(&mut self) -> Result<u64, Failure> {
        let raw = self.take(8)?;
        let mut bytes = [0u8; 8];
        bytes.copy_from_slice(raw);
        Ok(u64::from_le_bytes(bytes))
    }

    fn f32_bits(&mut self) -> Result<u32, Failure> {
        let raw = self.take(4)?;
        let mut bytes = [0u8; 4];
        bytes.copy_from_slice(raw);
        Ok(u32::from_le_bytes(bytes))
    }

    fn i32(&mut self) -> Result<i32, Failure> {
        let raw = self.take(4)?;
        let mut bytes = [0u8; 4];
        bytes.copy_from_slice(raw);
        Ok(i32::from_le_bytes(bytes))
    }

    fn byte(&mut self) -> Result<u8, Failure> {
        Ok(self.take(1)?[0])
    }

    fn take(&mut self, n: usize) -> Result<&[u8], Failure> {
        let Some(end) = self.at.checked_add(n) else {
            return Err(Failure::Object("truncated".to_string()));
        };
        if end > self.bytes.len() {
            return Err(Failure::Object("truncated".to_string()));
        }
        let slice = &self.bytes[self.at..end];
        self.at = end;
        Ok(slice)
    }

    fn remaining(&self) -> usize {
        self.bytes.len().saturating_sub(self.at)
    }
}

fn list_items(nodes: &[Node], inner: Slot) -> Result<Vec<Slot>, Failure> {
    match inner {
        Slot::Null => Ok(Vec::new()),
        Slot::Ref(index) => match nodes.get(index) {
            Some(Node::Array { items, .. }) => Ok(items.clone()),
            _ => Err(Failure::Object("list".to_string())),
        },
        _ => Err(Failure::Object("list".to_string())),
    }
}

fn show_slot(
    nodes: &[Node],
    slot: &Slot,
    seen: &mut HashMap<usize, u32>,
    next: &mut u32,
    out: &mut String,
) {
    match slot {
        Slot::Null => out.push_str("null"),
        Slot::I32(value) => {
            out.push_str("(i32 ");
            out.push_str(&value.to_string());
            out.push(')');
        }
        Slot::F64(bits) => {
            out.push_str("(f64 ");
            push_hex(out, *bits, 16);
            out.push(')');
        }
        Slot::F32(bits) => {
            out.push_str("(f32 ");
            push_hex(out, u64::from(*bits), 8);
            out.push(')');
        }
        Slot::Bool(value) => out.push_str(if *value { "(bool 1)" } else { "(bool 0)" }),
        Slot::Char(value) => {
            out.push_str("(char ");
            push_hex(out, u64::from(*value), 1);
            out.push(')');
        }
        Slot::LslStr(inner) => {
            out.push_str("(lslstr ");
            show_slot(nodes, inner, seen, next, out);
            out.push(')');
        }
        Slot::Vec3(x, y, z) => {
            out.push_str("(vec ");
            push_hex(out, *x, 16);
            out.push(' ');
            push_hex(out, *y, 16);
            out.push(' ');
            push_hex(out, *z, 16);
            out.push(')');
        }
        Slot::Rot(x, y, z, s) => {
            out.push_str("(rot ");
            push_hex(out, *x, 16);
            out.push(' ');
            push_hex(out, *y, 16);
            out.push(' ');
            push_hex(out, *z, 16);
            out.push(' ');
            push_hex(out, *s, 16);
            out.push(')');
        }
        Slot::Ref(index) => show_node(nodes, *index, seen, next, out),
    }
}

fn show_node(
    nodes: &[Node],
    index: usize,
    seen: &mut HashMap<usize, u32>,
    next: &mut u32,
    out: &mut String,
) {
    if let Some(id) = seen.get(&index) {
        out.push_str("(ref ");
        out.push_str(&id.to_string());
        out.push(')');
        return;
    }
    let id = *next;
    *next = next.saturating_add(1);
    seen.insert(index, id);
    let Some(node) = nodes.get(index) else {
        out.push_str("null");
        return;
    };
    match node {
        Node::String(text) => {
            out.push_str("(str ");
            out.push_str(&id.to_string());
            out.push_str(" \"");
            push_escaped(out, text);
            out.push_str("\")");
        }
        Node::List(items) => {
            out.push_str("(list ");
            out.push_str(&id.to_string());
            for item in items {
                out.push(' ');
                show_slot(nodes, item, seen, next, out);
            }
            out.push(')');
        }
        Node::Array { code, items } => {
            out.push_str("(arr ");
            out.push_str(&id.to_string());
            out.push(' ');
            // The stream stores the element code. `ch` is a `char[]`.
            out.push_str(code);
            out.push_str("[]");
            for item in items {
                out.push(' ');
                show_slot(nodes, item, seen, next, out);
            }
            out.push(')');
        }
        Node::PendingList | Node::PendingArray | Node::Empty => out.push_str("null"),
    }
}

fn push_hex(out: &mut String, value: u64, width: usize) {
    let text = format!("{value:X}");
    let pad = width.saturating_sub(text.len());
    for _ in 0..pad {
        out.push('0');
    }
    out.push_str(&text);
}

fn push_escaped(out: &mut String, text: &str) {
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            c if u32::from(c) < 0x20 => {
                out.push_str("\\u");
                push_hex(out, u64::from(u32::from(c)), 4);
            }
            c => out.push(c),
        }
    }
}

fn utf8_char_width(byte: u8) -> usize {
    match byte {
        0x00..=0x7F => 1,
        0xC2..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF4 => 4,
        _ => 0,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::{
        MIGRATE_BYTES, MIGRATE_DEPTH, MIGRATE_ITEMS, MIGRATE_STRING, migrate_text,
        read_migrate_arrays,
    };
    use crate::Failure;

    #[test]
    fn eleven_nulls_are_the_empty_slots() {
        let arrays = read_migrate_arrays(&[0; 11]).unwrap();
        let text = migrate_text(&arrays);
        assert_eq!(
            text,
            "\
arrays null
chars null
floats null
integers null
lists null
objects null
rotations null
strings null
vectors null
sdt-objects null
sdt-interfaces null
"
        );
    }

    #[test]
    fn one_integer_array_prints_its_type_code() {
        let mut bytes = vec![0, 0, 0];
        bytes.push(9);
        bytes.push(2);
        bytes.extend(b"in");
        bytes.extend(1i32.to_le_bytes());
        bytes.push(12);
        bytes.extend(42i32.to_le_bytes());
        bytes.extend([0; 7]);
        let arrays = read_migrate_arrays(&bytes).unwrap();
        assert!(migrate_text(&arrays).contains("integers (arr 0 in[] (i32 42))\n"));
    }

    #[test]
    fn a_blob_past_eight_mib_is_refused() {
        let bytes = vec![0u8; usize::try_from(MIGRATE_BYTES).unwrap() + 1];
        match read_migrate_arrays(&bytes) {
            Err(Failure::Limit { id }) => assert_eq!(id, ferroan_diag::YENGINE_MIGRATE_BYTES),
            Ok(_) => panic!("expected a limit"),
            Err(other) => panic!("expected a limit, got {other}"),
        }
    }

    #[test]
    fn an_array_past_the_item_budget_is_refused() {
        let mut bytes = vec![9, 2];
        bytes.extend(b"in");
        bytes.extend(i32::try_from(MIGRATE_ITEMS + 1).unwrap().to_le_bytes());
        match read_migrate_arrays(&bytes) {
            Err(Failure::Limit { id }) => assert_eq!(id, ferroan_diag::YENGINE_MIGRATE_ITEMS),
            Ok(_) => panic!("expected a limit"),
            Err(other) => panic!("expected a limit, got {other}"),
        }
    }

    #[test]
    fn a_string_past_one_mib_is_refused() {
        let mut bytes = vec![13];
        bytes.extend(seven(MIGRATE_STRING + 1));
        match read_migrate_arrays(&bytes) {
            Err(Failure::Limit { id }) => assert_eq!(id, ferroan_diag::YENGINE_MIGRATE_STRING),
            Ok(_) => panic!("expected a limit"),
            Err(other) => panic!("expected a limit, got {other}"),
        }
    }

    #[test]
    fn nested_lists_stop_at_the_depth_budget() {
        let mut inner = vec![0u8];
        for _ in 0..=MIGRATE_DEPTH {
            inner = list_holding(&inner);
        }
        let mut bytes = inner;
        bytes.extend([0; 10]);
        match read_migrate_arrays(&bytes) {
            Err(Failure::Limit { id }) => assert_eq!(id, ferroan_diag::YENGINE_MIGRATE_DEPTH),
            Ok(_) => panic!("expected a limit"),
            Err(other) => panic!("expected a limit, got {other}"),
        }
    }

    fn list_holding(inner: &[u8]) -> Vec<u8> {
        let mut bytes = vec![5, 9, 2];
        bytes.extend(b"ob");
        bytes.extend(1i32.to_le_bytes());
        bytes.extend(inner);
        bytes
    }

    fn seven(mut value: u64) -> Vec<u8> {
        let mut out = Vec::new();
        loop {
            let byte = u8::try_from(value & 0x7f).unwrap();
            value >>= 7;
            if value == 0 {
                out.push(byte);
                break;
            }
            out.push(byte | 0x80);
        }
        out
    }
}

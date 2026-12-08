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
//     SendArrays, RecvArrays, SendObjValue, RecvObjValue and String2SysType
//   Source/OpenSim.Region.ScriptEngine.Shared/LSL_Types.cs
//     list.Size
//   Source/OpenSim.Region.ScriptEngine.YEngine/XMRHeapTracker.cs
//     HeapTrackerObject.Size
//   OpenSim-NGC/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! The eleven global arrays `SendArrays` writes and `RecvArrays` reads back.
//!
//! `MigrateOut` sends `ehArgs` before the arrays, and both share one reference
//! table. [`MigrateReader`] keeps that table open. A length-zero array is null
//! on the wire; `RecvArrays` then substitutes an empty array of the slot type,
//! and that substitute is not a reference-table entry. `UpdateArraysHeapUse`
//! is not applied. `ReadString` replaces an ill-formed UTF-8 subsequence with
//! U+FFFD.

use std::collections::{HashMap, HashSet};
use std::fmt;

use ferroan_diag::{
    Kind, YENGINE_MIGRATE_BYTES, YENGINE_MIGRATE_DEPTH, YENGINE_MIGRATE_ITEMS,
    YENGINE_MIGRATE_STRING, refuse,
};

use crate::error::Failure;
use crate::slots::GlobalArray;

/// Most bytes [`MigrateReader::new`] will accept. `SendArrays` has no cap.
pub const MIGRATE_BYTES: u64 = 8 * 1024 * 1024;

/// Most values in one migration stream.
///
/// A list of shared strings costs 8 heap bytes and two values per entry, so
/// about 262,144 values fit in the default 1024 KiB heap. The cap stays above
/// that list.
pub const MIGRATE_ITEMS: u64 = 1_048_576;

/// Most nested lists and arrays, and the deepest `DUPREF` chain the list and
/// object walks follow after the read. The outermost container is depth 1.
/// LSL cannot nest lists, so this cap refuses nothing YEngine writes.
pub const MIGRATE_DEPTH: u64 = 64;

/// Most bytes in one migration string. `ReadString` has no cap.
///
/// The default heap allows 524,288 UTF-16 units, which can be 1,572,864 UTF-8
/// bytes. This cap is above that string.
pub const MIGRATE_STRING: u64 = 2 * 1024 * 1024;

pub(crate) const TAG_NULL: u8 = 0;
pub(crate) const TAG_LSLFLOAT: u8 = 2;
pub(crate) const TAG_LSLINT: u8 = 3;
pub(crate) const TAG_LSLKEY: u8 = 4;
pub(crate) const TAG_LSLLIST: u8 = 5;
pub(crate) const TAG_LSLROT: u8 = 6;
const TAG_LSLSTR: u8 = 7;
pub(crate) const TAG_LSLVEC: u8 = 8;
pub(crate) const TAG_SYSARRAY: u8 = 9;
pub(crate) const TAG_SYSDOUB: u8 = 10;
pub(crate) const TAG_SYSFLOAT: u8 = 11;
pub(crate) const TAG_SYSINT: u8 = 12;
pub(crate) const TAG_SYSSTR: u8 = 13;
pub(crate) const TAG_DUPREF: u8 = 15;
pub(crate) const TAG_SYSBOOL: u8 = 16;
pub(crate) const TAG_SYSCHAR: u8 = 20;

const SLOT_NAMES: [&str; 11] = [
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

#[derive(Clone, Copy)]
enum Slot {
    Null,
    I32(i32),
    LslInt(i32),
    F64(u64),
    LslFloat(u64),
    F32(u32),
    Bool(bool),
    Char(char),
    /// An `LSLString`. The inner string is a reference-table entry.
    /// `None` is a null `m_string`.
    LslStr(Option<usize>),
    Vec3(u64, u64, u64),
    Rot(u64, u64, u64, u64),
    /// A null slot after `RecvArrays` substituted `Array.Empty`.
    /// This object is not entered in the reference table.
    Empty(GlobalArray),
    Ref(usize),
}

enum Node {
    /// A list ident is null until its elements have been stored.
    PendingList,
    /// An array ident is the array itself while its elements are read.
    PendingArray {
        code: String,
    },
    /// A length-zero array is stored as null and still consumes an ident.
    Empty,
    String(String),
    List(ListBody),
    Array {
        code: String,
        items: Vec<Slot>,
    },
}

enum ListBody {
    /// `(object[])value ?? []` produced an empty `object[]`.
    Empty,
    /// The list's `Data` array. The array keeps its own ident.
    Array(usize),
}

/// One decoded value.
///
/// Floats are the raw IEEE bits. [`Value::Null`] is a null element.
/// [`MigrateArrays::get`] returns [`None`] when the index is past the end.
#[derive(Debug)]
pub enum Value<'a> {
    Null,
    I32(i32),
    LslInt(i32),
    F64(u64),
    LslFloat(u64),
    F32(u32),
    Bool(bool),
    Char(char),
    Str(&'a str),
    /// An `LSLString`. `None` is a null `m_string`.
    LslStr(Option<&'a str>),
    Vector {
        x: u64,
        y: u64,
        z: u64,
    },
    Rotation {
        x: u64,
        y: u64,
        z: u64,
        s: u64,
    },
    List(Values<'a>),
    /// `code` is the element type code, such as `in` or `de[]`.
    Array {
        code: &'a str,
        items: Values<'a>,
    },
}

impl PartialEq for Value<'_> {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Null, Self::Null) => true,
            (Self::I32(left), Self::I32(right)) => left == right,
            (Self::LslInt(left), Self::LslInt(right)) => left == right,
            (Self::F64(left), Self::F64(right)) => left == right,
            (Self::LslFloat(left), Self::LslFloat(right)) => left == right,
            (Self::F32(left), Self::F32(right)) => left == right,
            (Self::Bool(left), Self::Bool(right)) => left == right,
            (Self::Char(left), Self::Char(right)) => left == right,
            (Self::Str(left), Self::Str(right)) => left == right,
            (Self::LslStr(left), Self::LslStr(right)) => left == right,
            (
                Self::Vector {
                    x: lx,
                    y: ly,
                    z: lz,
                },
                Self::Vector {
                    x: rx,
                    y: ry,
                    z: rz,
                },
            ) => lx == rx && ly == ry && lz == rz,
            (
                Self::Rotation {
                    x: lx,
                    y: ly,
                    z: lz,
                    s: ls,
                },
                Self::Rotation {
                    x: rx,
                    y: ry,
                    z: rz,
                    s: rs,
                },
            ) => lx == rx && ly == ry && lz == rz && ls == rs,
            (Self::List(left), Self::List(right)) => left.same(right),
            (
                Self::Array {
                    code: left_code,
                    items: left,
                },
                Self::Array {
                    code: right_code,
                    items: right,
                },
            ) => left_code == right_code && left.same(right),
            _ => false,
        }
    }
}

/// A list or array body borrowed from a [`MigrateArrays`].
pub struct Values<'a> {
    nodes: &'a [Node],
    items: &'a [Slot],
}

impl fmt::Debug for Values<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Values")
            .field("len", &self.items.len())
            .finish()
    }
}

impl Values<'_> {
    #[must_use]
    pub fn len(&self) -> usize {
        self.items.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    #[must_use]
    pub fn get(&self, index: usize) -> Option<Value<'_>> {
        self.items.get(index).map(|slot| value_of(slot, self.nodes))
    }

    fn same(&self, other: &Self) -> bool {
        std::ptr::eq(self.items, other.items) && std::ptr::eq(self.nodes, other.nodes)
    }
}

/// The eleven arrays, in `SendArrays` order.
pub struct MigrateArrays {
    slots: [Slot; 11],
    nodes: Vec<Node>,
}

impl MigrateArrays {
    /// The value at `index` of one global array.
    ///
    /// [`None`] means the index is past the end, including an empty slot.
    /// A null element is [`Some`]`(Value::Null)`.
    #[must_use]
    pub fn get(&self, array: GlobalArray, index: usize) -> Option<Value<'_>> {
        let slot = self.slots.get(array.index())?;
        let Slot::Ref(id) = *slot else {
            return None;
        };
        let Node::Array { items, .. } = self.nodes.get(id)? else {
            return None;
        };
        items.get(index).map(|child| value_of(child, &self.nodes))
    }
}

/// A migration stream positioned on the next value.
///
/// `read_value` and `read_arrays` share the reference table. The caller
/// decides whether bytes after [`MigrateReader::position`] are an error.
pub struct MigrateReader<'a> {
    bytes: &'a [u8],
    at: usize,
    items: u64,
    depth: u64,
    graph: MigrateArrays,
    have_arrays: bool,
}

impl<'a> MigrateReader<'a> {
    /// Start at the first byte.
    ///
    /// # Errors
    ///
    /// Returns [`Failure::Limit`] when `bytes` is longer than [`MIGRATE_BYTES`].
    pub fn new(bytes: &'a [u8]) -> Result<Self, Failure> {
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
        Ok(Self {
            bytes,
            at: 0,
            items: 0,
            depth: 0,
            graph: MigrateArrays {
                slots: std::array::from_fn(|_| Slot::Null),
                nodes: Vec::new(),
            },
            have_arrays: false,
        })
    }

    /// Read one value and keep any reference it defines.
    ///
    /// # Errors
    ///
    /// Returns [`Failure::Limit`] when a Ferroan bound trips, and
    /// [`Failure::Object`] when the bytes are not a value this reader accepts.
    pub fn read_value(&mut self) -> Result<(), Failure> {
        let _ = self.read_one()?;
        Ok(())
    }

    /// Read the eleven `RecvArrays` slots on this same reference table.
    ///
    /// # Errors
    ///
    /// Returns [`Failure::Limit`] when a Ferroan bound trips, and
    /// [`Failure::Object`] when a slot, element, list or object is one
    /// `RecvArrays` rejects. Bytes after the arrays stay unread.
    pub fn read_arrays(&mut self) -> Result<(), Failure> {
        if self.have_arrays {
            return Err(Failure::Object("arrays".to_string()));
        }
        for slot in GlobalArray::ALL {
            self.take_slot(slot)?;
        }
        let mut lists_done = HashSet::new();
        self.check_lists(&mut lists_done)?;
        self.check_objects(&mut lists_done)?;
        self.have_arrays = true;
        Ok(())
    }

    /// The next unread byte.
    #[must_use]
    pub fn position(&self) -> usize {
        self.at
    }

    /// The arrays from a successful [`MigrateReader::read_arrays`].
    #[must_use]
    pub fn arrays(&self) -> Option<&MigrateArrays> {
        self.have_arrays.then_some(&self.graph)
    }

    /// Take the arrays from a successful [`MigrateReader::read_arrays`].
    ///
    /// # Errors
    ///
    /// Returns [`Failure::Object`] when the arrays have not been read.
    pub fn into_arrays(self) -> Result<MigrateArrays, Failure> {
        if self.have_arrays {
            Ok(self.graph)
        } else {
            Err(Failure::Object("arrays".to_string()))
        }
    }

    fn take_slot(&mut self, slot: GlobalArray) -> Result<(), Failure> {
        let value = self.read_one()?;
        let stored = match value {
            Slot::Null => Slot::Empty(slot),
            Slot::Ref(id) => {
                let code = self.array_code(id)?;
                // RecvArrays casts each slot to the field's array type
                // (`object[] objs = (object[])recver()`,
                // `XMRInstAbstract.cs` 230), and the cast is a reference
                // conversion: the objects slot also takes the reference
                // arrays covariant with `object[]`, so a `string[]` in the
                // slot restores as the `string[]` itself.
                if !reference_assigns(code, element_code(slot)) {
                    return Err(Failure::Object(format!("slot {}", slot.type_name())));
                }
                Slot::Ref(id)
            }
            _ => return Err(Failure::Object(format!("slot {}", slot.type_name()))),
        };
        let index = slot.index();
        let Some(place) = self.graph.slots.get_mut(index) else {
            return Err(Failure::Object("slot".to_string()));
        };
        *place = stored;
        Ok(())
    }

    fn read_one(&mut self) -> Result<Slot, Failure> {
        self.bump_items()?;
        match self.byte()? {
            TAG_NULL => Ok(Slot::Null),
            TAG_LSLFLOAT => Ok(Slot::LslFloat(self.f64_bits()?)),
            TAG_LSLINT => Ok(Slot::LslInt(self.i32()?)),
            TAG_LSLKEY | TAG_LSLSTR => self.read_lsl_string(),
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
            TAG_SYSCHAR => Ok(Slot::Char(self.utf8_char()?)),
            tag => Err(Failure::Object(format!("tag {tag}"))),
        }
    }

    /// `(string)RecvObjValue()` accepts only null, a string, or a reference
    /// that resolves to one of those. A nested key tag is not a string.
    fn read_lsl_string(&mut self) -> Result<Slot, Failure> {
        self.bump_items()?;
        match self.byte()? {
            TAG_NULL => Ok(Slot::LslStr(None)),
            TAG_SYSSTR => {
                let text = self.dotnet_string()?;
                let id = self.graph.nodes.len();
                self.graph.nodes.push(Node::String(text));
                Ok(Slot::LslStr(Some(id)))
            }
            TAG_DUPREF => {
                let index = self.ident()?;
                match self.graph.nodes.get(index) {
                    Some(Node::PendingList | Node::Empty) => Ok(Slot::LslStr(None)),
                    Some(Node::String(_)) => Ok(Slot::LslStr(Some(index))),
                    Some(_) => Err(Failure::Object("lsl string".to_string())),
                    None => Err(Failure::Object("reference".to_string())),
                }
            }
            _ => Err(Failure::Object("lsl string".to_string())),
        }
    }

    fn read_list(&mut self) -> Result<Slot, Failure> {
        self.enter()?;
        let read = self.read_list_body();
        self.leave();
        read
    }

    fn read_list_body(&mut self) -> Result<Slot, Failure> {
        let id = self.graph.nodes.len();
        self.graph.nodes.push(Node::PendingList);
        let data = self.read_one()?;
        let body = list_body(&self.graph.nodes, data)?;
        let Some(node) = self.graph.nodes.get_mut(id) else {
            return Err(Failure::Object("list".to_string()));
        };
        *node = Node::List(body);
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
        // String2SysType runs before the length is read.
        if !known_type(&code) {
            return Err(Failure::Object(format!("type code {code}")));
        }
        let length = self.i32()?;
        if length < 0 {
            return Err(Failure::Object("array length".to_string()));
        }
        let count = usize::try_from(length).unwrap_or(usize::MAX);
        // Each element is at least one tag byte. A longer claim cannot be a
        // value array, so it is not the item cap.
        if count > self.remaining() {
            return Err(Failure::Object("array length".to_string()));
        }
        if count == 0 {
            self.graph.nodes.push(Node::Empty);
            return Ok(Slot::Null);
        }
        let id = self.graph.nodes.len();
        self.graph
            .nodes
            .push(Node::PendingArray { code: code.clone() });
        let mut items = Vec::new();
        for _ in 0..count {
            let raw = self.read_one()?;
            items.push(store_element(&code, raw, &self.graph.nodes)?);
        }
        let Some(node) = self.graph.nodes.get_mut(id) else {
            return Err(Failure::Object("array".to_string()));
        };
        *node = Node::Array { code, items };
        Ok(Slot::Ref(id))
    }

    fn read_string_node(&mut self) -> Result<Slot, Failure> {
        let text = self.dotnet_string()?;
        let id = self.graph.nodes.len();
        self.graph.nodes.push(Node::String(text));
        Ok(Slot::Ref(id))
    }

    fn read_dup(&mut self) -> Result<Slot, Failure> {
        let index = self.ident()?;
        match self.graph.nodes.get(index) {
            Some(Node::PendingList | Node::Empty) => Ok(Slot::Null),
            Some(
                Node::PendingArray { .. } | Node::String(_) | Node::List(_) | Node::Array { .. },
            ) => Ok(Slot::Ref(index)),
            None => Err(Failure::Object("reference".to_string())),
        }
    }

    fn array_code(&self, id: usize) -> Result<&str, Failure> {
        match self.graph.nodes.get(id) {
            Some(Node::Array { code, .. }) => Ok(code),
            _ => Err(Failure::Object("slot".to_string())),
        }
    }

    fn ident(&mut self) -> Result<usize, Failure> {
        let raw = self.i32()?;
        usize::try_from(raw).map_err(|_| Failure::Object("reference".to_string()))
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
        let count = usize::try_from(len).unwrap_or(usize::MAX);
        let raw = self.take(count)?;
        // BinaryReader.ReadString decodes with Encoding.UTF8, which replaces
        // each ill-formed subsequence with U+FFFD.
        Ok(String::from_utf8_lossy(raw).into_owned())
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
        if width == 4 {
            // `BinaryReader.ReadChar` raises `ArgumentException` on four
            // UTF-8 bytes: a code point past U+FFFF does not fit one
            // `System.Char`.
            return Err(Failure::Object("char".to_string()));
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

    fn check_lists(&self, done: &mut HashSet<usize>) -> Result<(), Failure> {
        let Some(slot) = self.graph.slots.get(GlobalArray::Lists.index()) else {
            return Ok(());
        };
        let Slot::Ref(id) = *slot else {
            return Ok(());
        };
        let len = array_len(&self.graph.nodes, id)?;
        let mut visiting = Vec::new();
        for index in 0..len {
            let child = array_item(&self.graph.nodes, id, index)?;
            match child {
                Slot::Null => {}
                Slot::Ref(list_id) => self.check_list(list_id, &mut visiting, done)?,
                _ => return Err(Failure::Object("list".to_string())),
            }
        }
        Ok(())
    }

    fn check_list(
        &self,
        id: usize,
        visiting: &mut Vec<usize>,
        done: &mut HashSet<usize>,
    ) -> Result<(), Failure> {
        if done.contains(&id) {
            return Ok(());
        }
        if visiting.contains(&id) {
            return Err(Failure::Object("list".to_string()));
        }
        // A DUPREF chain is not nested on the wire, so the read depth stays
        // at one. The walk still follows one link per list.
        graph_depth(visiting)?;
        visiting.push(id);
        let result = self.list_elements(id, visiting, done);
        visiting.pop();
        result?;
        done.insert(id);
        Ok(())
    }

    fn list_elements(
        &self,
        id: usize,
        visiting: &mut Vec<usize>,
        done: &mut HashSet<usize>,
    ) -> Result<(), Failure> {
        let items = list_items(&self.graph.nodes, id)?;
        for index in 0..items {
            let child = list_item(&self.graph.nodes, id, index)?;
            self.list_element(child, visiting, done)?;
        }
        Ok(())
    }

    fn list_element(
        &self,
        slot: Slot,
        visiting: &mut Vec<usize>,
        done: &mut HashSet<usize>,
    ) -> Result<(), Failure> {
        match slot {
            Slot::Null => Err(Failure::Object("null entry in list".to_string())),
            Slot::LslInt(_)
            | Slot::LslFloat(_)
            | Slot::LslStr(_)
            | Slot::Vec3(_, _, _)
            | Slot::Rot(_, _, _, _)
            | Slot::I32(_)
            | Slot::F64(_)
            | Slot::F32(_) => Ok(()),
            Slot::Ref(id) => match self.graph.nodes.get(id) {
                Some(Node::String(_)) => Ok(()),
                Some(Node::List(_)) => self.check_list(id, visiting, done),
                _ => Err(Failure::Object("list element".to_string())),
            },
            _ => Err(Failure::Object("list element".to_string())),
        }
    }

    fn check_objects(&self, lists_done: &mut HashSet<usize>) -> Result<(), Failure> {
        let Some(slot) = self.graph.slots.get(GlobalArray::Objects.index()) else {
            return Ok(());
        };
        let Slot::Ref(id) = *slot else {
            return Ok(());
        };
        let len = array_len(&self.graph.nodes, id)?;
        let mut visiting = Vec::new();
        let mut done = HashSet::new();
        let mut lists = Vec::new();
        for index in 0..len {
            let child = array_item(&self.graph.nodes, id, index)?;
            self.size_object(child, &mut visiting, &mut done, &mut lists, lists_done)?;
        }
        Ok(())
    }

    fn size_object(
        &self,
        slot: Slot,
        visiting: &mut Vec<usize>,
        done: &mut HashSet<usize>,
        lists: &mut Vec<usize>,
        lists_done: &mut HashSet<usize>,
    ) -> Result<(), Failure> {
        match slot {
            Slot::Null
            | Slot::Char(_)
            | Slot::F64(_)
            | Slot::F32(_)
            | Slot::I32(_)
            | Slot::LslFloat(_)
            | Slot::LslInt(_)
            | Slot::Rot(_, _, _, _)
            | Slot::Vec3(_, _, _) => Ok(()),
            Slot::LslStr(None) => Err(Failure::Object("null lsl string".to_string())),
            Slot::LslStr(Some(_)) => Ok(()),
            Slot::Ref(id) => match self.graph.nodes.get(id) {
                Some(Node::String(_)) => Ok(()),
                Some(Node::List(_)) => self.check_list(id, lists, lists_done),
                Some(Node::Array { .. }) => self.size_array(id, visiting, done, lists, lists_done),
                _ => Err(Failure::Object("object".to_string())),
            },
            Slot::Bool(_) | Slot::Empty(_) => Err(Failure::Object("object".to_string())),
        }
    }

    fn size_array(
        &self,
        id: usize,
        visiting: &mut Vec<usize>,
        done: &mut HashSet<usize>,
        lists: &mut Vec<usize>,
        lists_done: &mut HashSet<usize>,
    ) -> Result<(), Failure> {
        if done.contains(&id) {
            return Ok(());
        }
        // HeapTrackerObject.Size walks a reference array with no cycle guard (TB245).
        // Ferroan refuses that cycle (D154).
        if visiting.contains(&id) {
            return Err(Failure::Object("object cycle".to_string()));
        }
        graph_depth(visiting)?;
        visiting.push(id);
        let result = self.size_array_body(id, visiting, done, lists, lists_done);
        visiting.pop();
        result?;
        done.insert(id);
        Ok(())
    }

    fn size_array_body(
        &self,
        id: usize,
        visiting: &mut Vec<usize>,
        done: &mut HashSet<usize>,
        lists: &mut Vec<usize>,
        lists_done: &mut HashSet<usize>,
    ) -> Result<(), Failure> {
        let (value_type, len) = match self.graph.nodes.get(id) {
            Some(Node::Array { code, items }) => (is_value_code(code), items.len()),
            _ => return Err(Failure::Object("object".to_string())),
        };
        if len == 0 {
            return Ok(());
        }
        // A value-type array sizes the first element and multiplies by the length.
        let last = if value_type { 1 } else { len };
        for index in 0..last {
            let child = array_item(&self.graph.nodes, id, index)?;
            self.size_object(child, visiting, done, lists, lists_done)?;
        }
        Ok(())
    }
}

/// The next link would make this walk deeper than [`MIGRATE_DEPTH`].
fn graph_depth(visiting: &[usize]) -> Result<(), Failure> {
    let depth = u64::try_from(visiting.len())
        .unwrap_or(u64::MAX)
        .saturating_add(1);
    if depth > MIGRATE_DEPTH {
        refuse(
            YENGINE_MIGRATE_DEPTH,
            Kind::Hard,
            MIGRATE_DEPTH,
            depth,
            "yengine.migrate",
        );
        return Err(Failure::Limit {
            id: YENGINE_MIGRATE_DEPTH,
        });
    }
    Ok(())
}

/// Read one `SendArrays` blob and require it to end there.
///
/// # Errors
///
/// Returns [`Failure::Limit`] when a Ferroan bound trips, and
/// [`Failure::Object`] when the bytes are not the eleven arrays.
pub fn read_migrate_arrays(bytes: &[u8]) -> Result<MigrateArrays, Failure> {
    let mut reader = MigrateReader::new(bytes)?;
    reader.read_arrays()?;
    if reader.position() != bytes.len() {
        return Err(Failure::Object("trailing".to_string()));
    }
    reader.into_arrays()
}

/// The text the value oracle writes for one blob.
#[must_use]
pub fn migrate_text(arrays: &MigrateArrays) -> String {
    let mut seen = HashMap::new();
    let mut next = 0u32;
    let mut out = String::new();
    for (name, slot) in SLOT_NAMES.iter().zip(arrays.slots.iter()) {
        out.push_str(name);
        out.push(' ');
        show_slot(&arrays.nodes, slot, &mut seen, &mut next, &mut out, 0);
        out.push('\n');
    }
    out
}

fn value_of<'a>(slot: &Slot, nodes: &'a [Node]) -> Value<'a> {
    match *slot {
        Slot::Null | Slot::Empty(_) => Value::Null,
        Slot::I32(value) => Value::I32(value),
        Slot::LslInt(value) => Value::LslInt(value),
        Slot::F64(bits) => Value::F64(bits),
        Slot::LslFloat(bits) => Value::LslFloat(bits),
        Slot::F32(bits) => Value::F32(bits),
        Slot::Bool(value) => Value::Bool(value),
        Slot::Char(value) => Value::Char(value),
        Slot::LslStr(None) => Value::LslStr(None),
        Slot::LslStr(Some(id)) => Value::LslStr(string_at(nodes, id)),
        Slot::Vec3(x, y, z) => Value::Vector { x, y, z },
        Slot::Rot(x, y, z, s) => Value::Rotation { x, y, z, s },
        Slot::Ref(id) => match nodes.get(id) {
            Some(Node::String(text)) => Value::Str(text),
            Some(Node::List(_)) => Value::List(Values {
                nodes,
                items: list_slice(nodes, id),
            }),
            Some(Node::Array { code, items }) => Value::Array {
                code,
                items: Values { nodes, items },
            },
            _ => Value::Null,
        },
    }
}

fn string_at(nodes: &[Node], id: usize) -> Option<&str> {
    match nodes.get(id) {
        Some(Node::String(text)) => Some(text),
        _ => None,
    }
}

fn list_slice(nodes: &[Node], id: usize) -> &[Slot] {
    match nodes.get(id) {
        Some(Node::List(ListBody::Array(data))) => match nodes.get(*data) {
            Some(Node::Array { items, .. }) => items,
            _ => &[],
        },
        _ => &[],
    }
}

fn list_body(nodes: &[Node], data: Slot) -> Result<ListBody, Failure> {
    match data {
        Slot::Null => Ok(ListBody::Empty),
        Slot::Ref(id) => match nodes.get(id) {
            // The cast is to object[], not to any reference array.
            Some(Node::Array { code, .. } | Node::PendingArray { code }) if code == "ob" => {
                Ok(ListBody::Array(id))
            }
            _ => Err(Failure::Object("list".to_string())),
        },
        _ => Err(Failure::Object("list".to_string())),
    }
}

fn list_items(nodes: &[Node], id: usize) -> Result<usize, Failure> {
    match nodes.get(id) {
        Some(Node::List(ListBody::Empty)) => Ok(0),
        Some(Node::List(ListBody::Array(data))) => array_len(nodes, *data),
        _ => Err(Failure::Object("list".to_string())),
    }
}

fn list_item(nodes: &[Node], id: usize, index: usize) -> Result<Slot, Failure> {
    let Some(slot) = list_slice(nodes, id).get(index).copied() else {
        return Err(Failure::Object("list".to_string()));
    };
    Ok(slot)
}

fn array_len(nodes: &[Node], id: usize) -> Result<usize, Failure> {
    match nodes.get(id) {
        Some(Node::Array { items, .. }) => Ok(items.len()),
        _ => Err(Failure::Object("array".to_string())),
    }
}

fn array_item(nodes: &[Node], id: usize, index: usize) -> Result<Slot, Failure> {
    match nodes.get(id) {
        Some(Node::Array { items, .. }) => items
            .get(index)
            .copied()
            .ok_or_else(|| Failure::Object("array".to_string())),
        _ => Err(Failure::Object("array".to_string())),
    }
}

pub(crate) fn element_code(slot: GlobalArray) -> &'static str {
    match slot {
        GlobalArray::Arrays => "xa",
        GlobalArray::Chars => "ch",
        GlobalArray::Floats => "do",
        GlobalArray::Integers => "in",
        GlobalArray::Lists => "li",
        GlobalArray::Objects => "ob",
        GlobalArray::Rotations => "ro",
        GlobalArray::Strings => "st",
        GlobalArray::Vectors => "ve",
        GlobalArray::SdtObjects => "sc",
        GlobalArray::SdtInterfaces => "de[]",
    }
}

fn display_code(slot: GlobalArray) -> &'static str {
    match slot {
        GlobalArray::Arrays => "xa[]",
        GlobalArray::Chars => "ch[]",
        GlobalArray::Floats => "do[]",
        GlobalArray::Integers => "in[]",
        GlobalArray::Lists => "li[]",
        GlobalArray::Objects => "ob[]",
        GlobalArray::Rotations => "ro[]",
        GlobalArray::Strings => "st[]",
        GlobalArray::Vectors => "ve[]",
        GlobalArray::SdtObjects => "sc[]",
        GlobalArray::SdtInterfaces => "de[][]",
    }
}

pub(crate) fn known_type(code: &str) -> bool {
    let mut rest = code;
    while let Some(inner) = rest.strip_suffix("[]") {
        rest = inner;
    }
    matches!(
        rest,
        "bo" | "ch" | "de" | "do" | "fl" | "in" | "li" | "ob" | "ro" | "sc" | "st" | "ve" | "xa"
    )
}

fn is_value_code(code: &str) -> bool {
    matches!(code, "bo" | "ch" | "do" | "fl" | "in" | "ro" | "ve")
}

fn is_reference_code(code: &str) -> bool {
    if !known_type(code) {
        return false;
    }
    code.ends_with("[]") || matches!(code, "de" | "li" | "ob" | "sc" | "st" | "xa")
}

/// `Array.SetValue`: null becomes the default, primitives widen, and a
/// reference must be assignable. The stored slot is the value after the set.
fn store_element(code: &str, slot: Slot, nodes: &[Node]) -> Result<Slot, Failure> {
    if matches!(slot, Slot::Null) {
        return default_for(code);
    }
    if code == "ob" {
        return Ok(slot);
    }
    if let Some(converted) = exact_or_widen(code, slot) {
        return Ok(converted);
    }
    if let Slot::Ref(id) = slot
        && ref_fits(code, id, nodes)?
    {
        return Ok(slot);
    }
    Err(Failure::Object("element".to_string()))
}

fn default_for(code: &str) -> Result<Slot, Failure> {
    Ok(match code {
        "bo" => Slot::Bool(false),
        "ch" => Slot::Char('\0'),
        "do" => Slot::F64(0),
        "fl" => Slot::F32(0),
        "in" => Slot::I32(0),
        // `default(Quaternion)` is zero, not `Quaternion.Identity`.
        "ro" => Slot::Rot(0, 0, 0, 0),
        "ve" => Slot::Vec3(0, 0, 0),
        other if is_reference_code(other) => Slot::Null,
        _ => return Err(Failure::Object("element".to_string())),
    })
}

fn exact_or_widen(code: &str, slot: Slot) -> Option<Slot> {
    let exact = match (code, slot) {
        ("bo", Slot::Bool(value)) => Some(Slot::Bool(value)),
        ("ch", Slot::Char(value)) => Some(Slot::Char(value)),
        ("do", Slot::F64(bits)) => Some(Slot::F64(bits)),
        ("fl", Slot::F32(bits)) => Some(Slot::F32(bits)),
        ("in", Slot::I32(value)) => Some(Slot::I32(value)),
        ("ro", Slot::Rot(x, y, z, s)) => Some(Slot::Rot(x, y, z, s)),
        ("ve", Slot::Vec3(x, y, z)) => Some(Slot::Vec3(x, y, z)),
        _ => None,
    };
    if exact.is_some() {
        return exact;
    }
    // RuntimeHelpers.CanPrimitiveWiden for the primitives this stream emits.
    // char widens to int, float and double. int widens to float and double.
    // float widens to double. bool, double and the LSL structs do not widen.
    match (slot, code) {
        (Slot::Char(ch), "in") => i32::try_from(u32::from(ch)).ok().map(Slot::I32),
        (Slot::Char(ch), "fl") => Some(Slot::F32((u32::from(ch) as f32).to_bits())),
        (Slot::Char(ch), "do") => Some(Slot::F64(f64::from(u32::from(ch)).to_bits())),
        (Slot::I32(value), "fl") => Some(Slot::F32((value as f32).to_bits())),
        (Slot::I32(value), "do") => Some(Slot::F64(f64::from(value).to_bits())),
        (Slot::F32(bits), "do") => Some(Slot::F64(f64::from(f32::from_bits(bits)).to_bits())),
        _ => None,
    }
}

fn ref_fits(target: &str, id: usize, nodes: &[Node]) -> Result<bool, Failure> {
    let fits = match nodes.get(id) {
        Some(Node::String(_)) => target == "st",
        Some(Node::List(_) | Node::PendingList) => target == "li",
        Some(Node::Array { code, .. } | Node::PendingArray { code }) => array_assigns(code, target),
        Some(Node::Empty) => false,
        None => return Err(Failure::Object("reference".to_string())),
    };
    Ok(fits)
}

/// `Array.SetValue` for an array value: `element` is the stored element code
/// of the value array, so its runtime type is that code plus `[]`, and
/// `location` is the type of the place the value is stored in. The runtime
/// stores an array value by reference conversion: the same type, the
/// `object` location every array is, or two array types whose element types
/// are reference-convertible — covariance. A value element type blocks the
/// covariance: `int[]` is an `object`, but it is not an `object[]`, and the
/// pin raises `InvalidCastException` at the typed assignment
/// (`XMRInstAbstract.cs` 1927) for the `int[]` in an `object[][]`. The
/// writer's `array_assigns` in `write.rs` models the same rule.
fn array_assigns(element: &str, location: &str) -> bool {
    if location == "ob" {
        return true;
    }
    match location.strip_suffix("[]") {
        Some(inner) => reference_assigns(element, inner),
        None => false,
    }
}

/// The implicit reference conversion `value` → `target`: the same type,
/// anything reference-typed to `object`, or two array types whose element
/// types are reference-convertible. This is also the slot rule: `RecvArrays`
/// casts each slot to the field's array type (`object[] objs =
/// (object[])recver()`, `XMRInstAbstract.cs` 230), and the cast succeeds
/// exactly when the slot array's element code reference-converts to the
/// field's element code.
fn reference_assigns(value: &str, target: &str) -> bool {
    if value == target {
        return true;
    }
    if target == "ob" {
        return is_reference_code(value);
    }
    match (value.strip_suffix("[]"), target.strip_suffix("[]")) {
        (Some(source), Some(destination)) => reference_assigns(source, destination),
        _ => false,
    }
}

fn show_slot(
    nodes: &[Node],
    slot: &Slot,
    seen: &mut HashMap<usize, u32>,
    next: &mut u32,
    out: &mut String,
    depth: u64,
) {
    match slot {
        Slot::Null => out.push_str("null"),
        Slot::I32(value) => push_wrapped(out, "i32", &value.to_string()),
        Slot::LslInt(value) => push_wrapped(out, "lslint", &value.to_string()),
        Slot::F64(bits) => push_hex_word(out, "f64", *bits, 16),
        Slot::LslFloat(bits) => push_hex_word(out, "lslfloat", *bits, 16),
        Slot::F32(bits) => push_hex_word(out, "f32", u64::from(*bits), 8),
        Slot::Bool(value) => out.push_str(if *value { "(bool 1)" } else { "(bool 0)" }),
        Slot::Char(value) => {
            out.push_str("(char ");
            push_hex(out, u64::from(u32::from(*value)), 1);
            out.push(')');
        }
        Slot::LslStr(None) => out.push_str("(lslstr null)"),
        Slot::LslStr(Some(id)) => {
            out.push_str("(lslstr ");
            show_node(nodes, *id, seen, next, out, depth.saturating_add(1));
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
        Slot::Empty(slot) => {
            let id = *next;
            *next = next.saturating_add(1);
            out.push_str("(arr ");
            out.push_str(&id.to_string());
            out.push(' ');
            out.push_str(display_code(*slot));
            out.push(')');
        }
        Slot::Ref(index) => show_node(nodes, *index, seen, next, out, depth.saturating_add(1)),
    }
}

fn push_wrapped(out: &mut String, kind: &str, value: &str) {
    out.push('(');
    out.push_str(kind);
    out.push(' ');
    out.push_str(value);
    out.push(')');
}

fn push_hex_word(out: &mut String, kind: &str, bits: u64, width: usize) {
    out.push('(');
    out.push_str(kind);
    out.push(' ');
    push_hex(out, bits, width);
    out.push(')');
}

fn show_node(
    nodes: &[Node],
    index: usize,
    seen: &mut HashMap<usize, u32>,
    next: &mut u32,
    out: &mut String,
    depth: u64,
) {
    // The slot array sits outside a `DUPREF` chain. A chain of
    // [`MIGRATE_DEPTH`] lists is one frame deeper than the cap.
    if depth > MIGRATE_DEPTH.saturating_add(1) {
        out.push_str("null");
        return;
    }
    if let Some(id) = seen.get(&index) {
        out.push_str("(ref ");
        out.push_str(&id.to_string());
        out.push(')');
        return;
    }
    let id = *next;
    *next = next.saturating_add(1);
    seen.insert(index, id);
    let kind = match nodes.get(index) {
        Some(Node::String(_)) => ShowKind::String,
        Some(Node::List(_)) => ShowKind::List,
        Some(Node::Array { .. }) => ShowKind::Array,
        _ => ShowKind::Null,
    };
    match kind {
        ShowKind::String => {
            let Some(text) = string_at(nodes, index).map(str::to_string) else {
                out.push_str("null");
                return;
            };
            out.push_str("(str ");
            out.push_str(&id.to_string());
            out.push_str(" \"");
            push_escaped(out, &text);
            out.push_str("\")");
        }
        ShowKind::List => {
            out.push_str("(list ");
            out.push_str(&id.to_string());
            let count = list_slice(nodes, index).len();
            for item_index in 0..count {
                let item = list_slice(nodes, index)[item_index];
                out.push(' ');
                show_slot(nodes, &item, seen, next, out, depth);
            }
            out.push(')');
        }
        ShowKind::Array => {
            let (code, count) = match nodes.get(index) {
                Some(Node::Array { code, items }) => (code.clone(), items.len()),
                _ => {
                    out.push_str("null");
                    return;
                }
            };
            out.push_str("(arr ");
            out.push_str(&id.to_string());
            out.push(' ');
            out.push_str(&code);
            out.push_str("[]");
            for item_index in 0..count {
                let item = match nodes.get(index) {
                    Some(Node::Array { items, .. }) => items[item_index],
                    _ => return,
                };
                out.push(' ');
                show_slot(nodes, &item, seen, next, out, depth);
            }
            out.push(')');
        }
        ShowKind::Null => out.push_str("null"),
    }
}

enum ShowKind {
    String,
    List,
    Array,
    Null,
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
        MIGRATE_BYTES, MIGRATE_DEPTH, MIGRATE_ITEMS, MIGRATE_STRING, MigrateReader, Value,
        migrate_text, read_migrate_arrays,
    };
    use crate::slots::GlobalArray;
    use crate::{Failure, assign_global_slots, tokenize};

    #[test]
    fn eleven_nulls_are_empty_slot_arrays() {
        let arrays = read_migrate_arrays(&[0; 11]).unwrap();
        let text = migrate_text(&arrays);
        assert_eq!(
            text,
            "\
arrays (arr 0 xa[])
chars (arr 1 ch[])
floats (arr 2 do[])
integers (arr 3 in[])
lists (arr 4 li[])
objects (arr 5 ob[])
rotations (arr 6 ro[])
strings (arr 7 st[])
vectors (arr 8 ve[])
sdt-objects (arr 9 sc[])
sdt-interfaces (arr 10 de[][])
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
        assert!(migrate_text(&arrays).contains("integers (arr 3 in[] (i32 42))\n"));
    }

    #[test]
    fn nested_lsl_keys_are_not_a_string() {
        let mut bytes = vec![0x04; 60_000];
        bytes.extend([0x00; 11]);
        match read_migrate_arrays(&bytes) {
            Err(Failure::Object(_)) => {}
            Ok(_) => panic!("expected an object failure"),
            Err(other) => panic!("expected an object failure, got {other}"),
        }
    }

    #[test]
    fn get_uses_the_p4_24a_slot() {
        let stream = tokenize("integer count;").unwrap();
        let globals = assign_global_slots(&stream.tokens);
        let global = globals.first().unwrap();
        let array = GlobalArray::from_type_name(&global.type_name).unwrap();
        let index = usize::try_from(global.index).unwrap();
        let mut bytes = vec![0, 0, 0];
        bytes.push(9);
        bytes.push(2);
        bytes.extend(b"in");
        bytes.extend(1i32.to_le_bytes());
        bytes.push(12);
        bytes.extend(42i32.to_le_bytes());
        bytes.extend([0; 7]);
        let arrays = read_migrate_arrays(&bytes).unwrap();
        assert_eq!(arrays.get(array, index), Some(Value::I32(42)));
        assert_eq!(arrays.get(array, index + 1), None);
    }

    #[test]
    fn lsl_int_stays_distinct_from_sys_int() {
        let mut bytes = vec![0, 0, 0, 0, 9, 2];
        bytes.extend(b"li");
        bytes.extend(1i32.to_le_bytes());
        bytes.push(5);
        bytes.push(9);
        bytes.push(2);
        bytes.extend(b"ob");
        bytes.extend(2i32.to_le_bytes());
        bytes.push(3);
        bytes.extend(7i32.to_le_bytes());
        bytes.push(12);
        bytes.extend(7i32.to_le_bytes());
        bytes.extend([0; 6]);
        let arrays = read_migrate_arrays(&bytes).unwrap();
        let Value::List(items) = arrays.get(GlobalArray::Lists, 0).unwrap() else {
            panic!("lists[0] is not a list");
        };
        assert_eq!(items.get(0), Some(Value::LslInt(7)));
        assert_eq!(items.get(1), Some(Value::I32(7)));
    }

    #[test]
    fn an_int_widens_into_a_double_slot() {
        let mut bytes = vec![0, 0, 9, 2];
        bytes.extend(b"do");
        bytes.extend(1i32.to_le_bytes());
        bytes.push(12);
        bytes.extend(2i32.to_le_bytes());
        bytes.extend([0; 8]);
        let arrays = read_migrate_arrays(&bytes).unwrap();
        assert_eq!(
            arrays.get(GlobalArray::Floats, 0),
            Some(Value::F64(f64::from(2).to_bits()))
        );
    }

    #[test]
    fn a_char_widens_into_an_int_slot() {
        let mut bytes = vec![0, 0, 0, 9, 2];
        bytes.extend(b"in");
        bytes.extend(1i32.to_le_bytes());
        bytes.push(20);
        bytes.push(b'A');
        bytes.extend([0; 7]);
        let arrays = read_migrate_arrays(&bytes).unwrap();
        assert_eq!(arrays.get(GlobalArray::Integers, 0), Some(Value::I32(65)));
    }

    #[test]
    fn a_four_byte_char_is_refused() {
        // The pinned `ReadChar` raises on a code point past U+FFFF, and the
        // fixture's char-4byte case captures that refusal; the reader
        // refuses the same stream.
        let mut bytes = vec![0];
        bytes.push(9);
        bytes.push(2);
        bytes.extend(b"ch");
        bytes.extend(1i32.to_le_bytes());
        bytes.push(20);
        bytes.extend([0xF0, 0x9F, 0xA6, 0x80]);
        bytes.extend([0; 9]);
        match read_migrate_arrays(&bytes) {
            Err(Failure::Object(_)) => {}
            Ok(_) => panic!("expected an object failure"),
            Err(other) => panic!("expected an object failure, got {other}"),
        }
    }

    #[test]
    fn a_string_array_slot_is_the_objects_slot() {
        // RecvArrays casts the objects slot with (object[])recver()
        // (XMRInstAbstract.cs 230) and array covariance lets a string[]
        // pass that cast: the fixture's slot-string-array case restores
        // the slot as the string[] itself, and the reader does the same.
        let mut bytes = vec![0, 0, 0, 0, 0, 9, 2];
        bytes.extend(b"st");
        bytes.extend(1i32.to_le_bytes());
        bytes.push(13);
        bytes.push(1);
        bytes.push(b'x');
        bytes.extend([0; 5]);
        let arrays = read_migrate_arrays(&bytes).unwrap();
        assert_eq!(arrays.get(GlobalArray::Objects, 0), Some(Value::Str("x")));
        assert!(
            migrate_text(&arrays).contains("objects (arr 5 st[] (str 6 \"x\"))\n"),
            "{}",
            migrate_text(&arrays)
        );
    }

    #[test]
    fn an_int_array_is_not_an_object_array() {
        // An ob[] whose element is an ob[] holding an int[]: the pin's
        // SetValue raises InvalidCastException (XMRInstAbstract.cs 1927),
        // the fixture's int-in-object-jagged case captures the refusal,
        // and the reader refuses the same stream. Covariance needs a
        // reference element type, and int is not one.
        let bytes = [
            0, 0, 0, 0, 0, 9, 2, b'o', b'b', 1, 0, 0, 0, 9, 4, b'o', b'b', b'[', b']', 1, 0, 0, 0,
            9, 2, b'i', b'n', 1, 0, 0, 0, 12, 1, 0, 0, 0, 0, 0, 0, 0, 0,
        ];
        match read_migrate_arrays(&bytes) {
            Err(Failure::Object(_)) => {}
            Ok(_) => panic!("expected an object failure"),
            Err(other) => panic!("expected an object failure, got {other}"),
        }
    }

    #[test]
    fn nulls_in_an_int_array_past_the_old_item_precheck_are_zero() {
        let count = 70_000i32;
        let mut bytes = vec![0, 0, 0, 9, 2];
        bytes.extend(b"in");
        bytes.extend(count.to_le_bytes());
        bytes.extend(std::iter::repeat_n(0u8, usize::try_from(count).unwrap()));
        bytes.extend([0; 7]);
        let arrays = read_migrate_arrays(&bytes).unwrap();
        assert_eq!(arrays.get(GlobalArray::Integers, 0), Some(Value::I32(0)));
        assert_eq!(
            arrays.get(GlobalArray::Integers, 69_999),
            Some(Value::I32(0))
        );
    }

    #[test]
    fn a_string_between_one_and_two_mib_is_read() {
        let len = (1024 * 1024) + 1;
        let mut bytes = vec![0; 7];
        bytes.push(9);
        bytes.push(2);
        bytes.extend(b"st");
        bytes.extend(1i32.to_le_bytes());
        bytes.push(13);
        bytes.extend(seven(u64::try_from(len).unwrap()));
        bytes.extend(std::iter::repeat_n(b'a', len));
        bytes.extend([0; 3]);
        let arrays = read_migrate_arrays(&bytes).unwrap();
        let Value::Str(text) = arrays.get(GlobalArray::Strings, 0).unwrap() else {
            panic!("strings[0] is not a string");
        };
        assert_eq!(text.len(), len);
    }

    #[test]
    fn a_self_array_is_refused() {
        let bytes = [
            0, 0, 0, 0, 0, 9, 2, b'o', b'b', 1, 0, 0, 0, 15, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        ];
        match read_migrate_arrays(&bytes) {
            Err(Failure::Object(_)) => {}
            Ok(_) => panic!("expected an object failure"),
            Err(other) => panic!("expected an object failure, got {other}"),
        }
    }

    #[test]
    fn a_null_list_element_is_refused() {
        let mut bytes = vec![0, 0, 0, 0, 9, 2];
        bytes.extend(b"li");
        bytes.extend(1i32.to_le_bytes());
        bytes.push(5);
        bytes.push(9);
        bytes.push(2);
        bytes.extend(b"ob");
        bytes.extend(1i32.to_le_bytes());
        bytes.push(0);
        bytes.extend([0; 6]);
        match read_migrate_arrays(&bytes) {
            Err(Failure::Object(_)) => {}
            Ok(_) => panic!("expected an object failure"),
            Err(other) => panic!("expected an object failure, got {other}"),
        }
    }

    #[test]
    fn list_data_must_be_an_object_array() {
        let mut bytes = vec![0, 0, 0, 0, 9, 2];
        bytes.extend(b"li");
        bytes.extend(1i32.to_le_bytes());
        bytes.push(5);
        bytes.push(9);
        bytes.push(2);
        bytes.extend(b"in");
        bytes.extend(1i32.to_le_bytes());
        bytes.push(0);
        bytes.extend([0; 6]);
        match read_migrate_arrays(&bytes) {
            Err(Failure::Object(_)) => {}
            Ok(_) => panic!("expected an object failure"),
            Err(other) => panic!("expected an object failure, got {other}"),
        }
    }

    #[test]
    fn an_unknown_type_code_is_refused_before_its_length() {
        // The length and the other ten slots are present. Dropping the type
        // check would read a zero-length array and accept the blob.
        let mut bytes = vec![9, 2, b'z', b'z'];
        bytes.extend(0i32.to_le_bytes());
        bytes.extend([0; 10]);
        match read_migrate_arrays(&bytes) {
            Err(Failure::Object(_)) => {}
            Ok(_) => panic!("expected an object failure"),
            Err(other) => panic!("expected an object failure, got {other}"),
        }
    }

    #[test]
    fn invalid_utf8_in_a_string_is_replaced() {
        let mut bytes = vec![0; 7];
        bytes.push(9);
        bytes.push(2);
        bytes.extend(b"st");
        bytes.extend(1i32.to_le_bytes());
        bytes.push(13);
        bytes.push(6);
        bytes.extend([0x61, 0xFF, 0x62, 0x80, 0xC3, 0xA9]);
        bytes.extend([0; 3]);
        let arrays = read_migrate_arrays(&bytes).unwrap();
        let Value::Str(text) = arrays.get(GlobalArray::Strings, 0).unwrap() else {
            panic!("strings[0] is not a string");
        };
        assert_eq!(text, "a\u{FFFD}b\u{FFFD}é");
    }

    #[test]
    fn a_long_dupref_list_chain_does_not_overflow() {
        let count = 20_000usize;
        let bytes = dupref_lists_then_objects(count);
        let arrays = read_migrate_arrays(&bytes).unwrap();
        let text = migrate_text(&arrays);
        assert!(text.contains("(lslint 0)"), "{text}");
        assert!(text.contains("(ref "), "{text}");
    }

    #[test]
    fn a_dupref_chain_of_sixty_four_is_read() {
        let bytes = lead_list_chain(usize::try_from(MIGRATE_DEPTH).unwrap());
        let mut reader = MigrateReader::new(&bytes).unwrap();
        for _ in 0..MIGRATE_DEPTH {
            reader.read_value().unwrap();
        }
        reader.read_arrays().unwrap();
        assert_eq!(reader.position(), bytes.len());
        let text = migrate_text(reader.arrays().unwrap());
        assert!(text.contains("(lslint 0)"), "{text}");
    }

    #[test]
    fn a_dupref_chain_past_the_depth_budget_is_refused() {
        let count = usize::try_from(MIGRATE_DEPTH).unwrap() + 1;
        let bytes = lead_list_chain(count);
        let mut reader = MigrateReader::new(&bytes).unwrap();
        for _ in 0..count {
            reader.read_value().unwrap();
        }
        match reader.read_arrays() {
            Err(Failure::Limit { id }) => assert_eq!(id, ferroan_diag::YENGINE_MIGRATE_DEPTH),
            Ok(()) => panic!("expected a limit"),
            Err(other) => panic!("expected a limit, got {other}"),
        }
    }

    /// `iarLists` holds `L1=[0], L2=[L1], …` in definition order, then
    /// `iarObjects` holds one `DUPREF` of the last list.
    fn dupref_lists_then_objects(count: usize) -> Vec<u8> {
        let mut bytes = vec![0, 0, 0, 0];
        bytes.push(9);
        bytes.push(2);
        bytes.extend(b"li");
        bytes.extend(i32::try_from(count).unwrap().to_le_bytes());
        bytes.extend(list_of_lsl_int_zero());
        let mut prev_list = 1i32;
        for k in 1..count {
            let list_index = 1 + i32::try_from(k).unwrap() * 2;
            bytes.extend(list_of_dup(prev_list));
            prev_list = list_index;
        }
        bytes.push(9);
        bytes.push(2);
        bytes.extend(b"ob");
        bytes.extend(1i32.to_le_bytes());
        bytes.push(15);
        bytes.extend(prev_list.to_le_bytes());
        bytes.extend([0; 5]);
        bytes
    }

    /// `count` lists defined before the arrays. The lists slot holds only the
    /// last one, so the walk starts at the deep end.
    fn lead_list_chain(count: usize) -> Vec<u8> {
        let mut bytes = list_of_lsl_int_zero();
        let mut prev_list = 0i32;
        for k in 1..count {
            let list_index = i32::try_from(k).unwrap() * 2;
            bytes.extend(list_of_dup(prev_list));
            prev_list = list_index;
        }
        bytes.extend([0, 0, 0, 0]);
        bytes.push(9);
        bytes.push(2);
        bytes.extend(b"li");
        bytes.extend(1i32.to_le_bytes());
        bytes.push(15);
        bytes.extend(prev_list.to_le_bytes());
        bytes.extend([0; 6]);
        bytes
    }

    fn list_of_lsl_int_zero() -> Vec<u8> {
        let mut bytes = vec![5, 9, 2];
        bytes.extend(b"ob");
        bytes.extend(1i32.to_le_bytes());
        bytes.push(3);
        bytes.extend(0i32.to_le_bytes());
        bytes
    }

    fn list_of_dup(index: i32) -> Vec<u8> {
        let mut bytes = vec![5, 9, 2];
        bytes.extend(b"ob");
        bytes.extend(1i32.to_le_bytes());
        bytes.push(15);
        bytes.extend(index.to_le_bytes());
        bytes
    }

    #[test]
    fn a_lead_empty_array_offsets_later_references() {
        let mut bytes = vec![9, 2];
        bytes.extend(b"ob");
        bytes.extend(0i32.to_le_bytes());
        bytes.extend([0; 4]);
        bytes.push(9);
        bytes.push(2);
        bytes.extend(b"li");
        bytes.extend(1i32.to_le_bytes());
        bytes.push(5);
        bytes.push(9);
        bytes.push(2);
        bytes.extend(b"ob");
        bytes.extend(1i32.to_le_bytes());
        bytes.push(13);
        bytes.push(1);
        bytes.push(b'a');
        bytes.push(9);
        bytes.push(2);
        bytes.extend(b"ob");
        bytes.extend(2i32.to_le_bytes());
        bytes.push(15);
        bytes.extend(2i32.to_le_bytes());
        bytes.push(15);
        bytes.extend(4i32.to_le_bytes());
        bytes.extend([0; 5]);
        let mut reader = MigrateReader::new(&bytes).unwrap();
        reader.read_value().unwrap();
        reader.read_arrays().unwrap();
        assert_eq!(reader.position(), bytes.len());
        let text = migrate_text(reader.arrays().unwrap());
        assert_eq!(
            text,
            "\
arrays (arr 0 xa[])
chars (arr 1 ch[])
floats (arr 2 do[])
integers (arr 3 in[])
lists (arr 4 li[] (list 5 (str 6 \"a\")))
objects (arr 7 ob[] (ref 5) (ref 6))
rotations (arr 8 ro[])
strings (arr 9 st[])
vectors (arr 10 ve[])
sdt-objects (arr 11 sc[])
sdt-interfaces (arr 12 de[][])
"
        );
        assert!(
            read_migrate_arrays(&bytes).is_err()
                || migrate_text(&read_migrate_arrays(&bytes).unwrap()) != text
        );
    }

    #[test]
    fn trailing_bytes_belong_to_the_caller() {
        let mut bytes = vec![0; 11];
        bytes.push(0);
        match read_migrate_arrays(&bytes) {
            Err(Failure::Object(_)) => {}
            Ok(_) => panic!("expected an object failure"),
            Err(other) => panic!("expected an object failure, got {other}"),
        }
        let mut reader = MigrateReader::new(&bytes).unwrap();
        reader.read_arrays().unwrap();
        assert_eq!(reader.position(), 11);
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
    fn a_length_past_the_unread_bytes_is_not_a_value() {
        let mut bytes = vec![9, 2];
        bytes.extend(b"in");
        bytes.extend(50i32.to_le_bytes());
        match read_migrate_arrays(&bytes) {
            Err(Failure::Object(_)) => {}
            Ok(_) => panic!("expected an object failure"),
            Err(other) => panic!("expected an object failure, got {other}"),
        }
    }

    #[test]
    fn the_running_item_cap_still_refuses() {
        let count = usize::try_from(MIGRATE_ITEMS).unwrap();
        let mut bytes = vec![9, 2];
        bytes.extend(b"in");
        bytes.extend(i32::try_from(count).unwrap().to_le_bytes());
        bytes.extend(std::iter::repeat_n(0u8, count));
        match read_migrate_arrays(&bytes) {
            Err(Failure::Limit { id }) => assert_eq!(id, ferroan_diag::YENGINE_MIGRATE_ITEMS),
            Ok(_) => panic!("expected a limit"),
            Err(other) => panic!("expected a limit, got {other}"),
        }
    }

    #[test]
    fn a_string_past_two_mib_is_refused() {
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

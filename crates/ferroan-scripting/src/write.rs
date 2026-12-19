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
//     MigrateOut, SendObjValue, SendArrays, SysType2String and
//     KnownSysType2String
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The write side of the value codec: `SendObjValue` and `SendArrays`.
//!
//! [`MigrateWriter`] is the pair of [`crate::MigrateReader`]. It writes the
//! bytes `MigrateOut` writes for the values, on one reference table:
//! `migrateOutObjects` keys arrays and lists by their identity and strings by
//! their content, and `migrateOutLists` keys each list's data by the same
//! identity, so a second sight of a list, an array or an equal string is a
//! `DUPREF`. `MigrateOut` sends `ehArgs` before the arrays on that same
//! table; [`MigrateWriter::send`] writes one such value and
//! [`MigrateWriter::send_arrays`] writes the eleven slots in
//! [`GlobalArray::ALL`] order.
//!
//! The writer does not write the scalars `MigrateOut` writes around the arrays
//! (`doGblInit`, `stateCode`, `eventCode`), the `newStateCode` marker, stack
//! frames or the closing empty string, and not the two snapshot header bytes
//! or the XML wrapper. The snapshot this codec feeds carries no stack frames.
//!
//! `LSL_Key` and `LSL_String` are the same type, `LSL_Types.LSLString`, and
//! `SendObjValue` tests `LSL_Key` first, so every string object leaves as an
//! `LSLKEY` and the `LSLSTR` tag is never written. [`Encode::LslStr`] follows
//! that.
//!
//! Arrays and lists are keyed by the `Rc` the caller holds: two slots
//! holding the same `Rc` are one object and the second is a `DUPREF`.
//! Strings are keyed by content: `migrateOutObjects` is a
//! `Dictionary<object, int>` and `System.String` compares by value, so two
//! separately allocated strings of equal content are one string and the
//! second is a `DUPREF` (`XMRInstAbstract.cs` 1489 and 1640). The writer
//! keeps every registered array, list and string alive, so no other object
//! takes a registered address while the table holds it.
//!
//! The four bounds are the reader's: [`MIGRATE_BYTES`], [`MIGRATE_ITEMS`],
//! [`MIGRATE_DEPTH`] and [`MIGRATE_STRING`], reported through the same limit
//! ids. A value past a bound is refused before it is written, so a blob the
//! writer produces is one the reader accepts.
//!
//! An element the read side would refuse is refused before it is written,
//! for the same reason: `RecvObjValue` stores elements with `Array.SetValue`
//! (`XMRInstAbstract.cs` 1927), which accepts an exact primitive, a
//! widening, null and reference-assignable values, and raises on the rest.
//! [`write_fits`] mirrors those rules, and a `char` past U+FFFF never
//! reaches the tag: `BinaryReader.ReadChar` raises `ArgumentException` on
//! the four UTF-8 bytes (`XMRInstAbstract.cs` 1944).
//!
//! An element that fits is written as the value `Array.SetValue` stores:
//! the pinned sender reads the typed array back (`array.GetValue(i)`,
//! `XMRInstAbstract.cs` 1673) before serializing it, so a `char` in an
//! `int[]` leaves as the stored `int` and a null in a value-type array
//! leaves as the stored default ([`stored_element`]). An array value is
//! stored by reference conversion only: array covariance is real for
//! reference element types (`string[]` is an `object[]`) and not for value
//! element types (`int[]` is not an `object[]`), and a slot takes the
//! arrays the pin's cast accepts ([`reference_assigns`]).

use std::collections::HashMap;
use std::rc::Rc;

use ferroan_diag::{
    Kind, YENGINE_MIGRATE_BYTES, YENGINE_MIGRATE_DEPTH, YENGINE_MIGRATE_ITEMS,
    YENGINE_MIGRATE_STRING, refuse,
};

use crate::codec::{
    MIGRATE_BYTES, MIGRATE_DEPTH, MIGRATE_ITEMS, MIGRATE_STRING, TAG_DUPREF, TAG_LSLFLOAT,
    TAG_LSLINT, TAG_LSLKEY, TAG_LSLLIST, TAG_LSLROT, TAG_LSLVEC, TAG_NULL, TAG_SYSARRAY,
    TAG_SYSBOOL, TAG_SYSCHAR, TAG_SYSDOUB, TAG_SYSFLOAT, TAG_SYSINT, TAG_SYSSTR, element_code,
    known_type,
};
use crate::error::Failure;
use crate::slots::GlobalArray;

/// One value [`MigrateWriter::send`] writes, the runtime types `SendObjValue`
/// tests for.
///
/// Floats are written as their IEEE bits. [`Encode::LslFloat`] is the `double`
/// `LSLFloat.value` holds; [`Encode::Float`] is a `System.Single`, which only
/// an `object[]` can carry. A NaN leaves as the bits it was given: .NET's
/// `double.NaN` constant is `0xFFF8_0000_0000_0000`, not Rust's `f64::NAN`.
#[derive(Clone, Debug)]
pub enum Encode {
    /// `null`.
    Null,
    /// `System.Boolean`.
    Bool(bool),
    /// `System.Char`, written as its UTF-8 bytes, as `BinaryWriter.Write`
    /// does. A `char` past U+FFFF is refused: `BinaryReader.ReadChar` raises
    /// `ArgumentException` on the four UTF-8 bytes.
    Char(char),
    /// `System.Int32`.
    Int(i32),
    /// `System.Single`.
    Float(f32),
    /// `System.Double`.
    Double(f64),
    /// `LSLInteger`.
    LslInt(i32),
    /// `LSLFloat`. Its `value` is a `double`.
    LslFloat(f64),
    /// `LSLString`, which is both `LSL_Key` and `LSL_String`. `None` is a null
    /// `m_string`. The tag is always `LSLKEY`: `SendObjValue` tests `LSL_Key`
    /// first and the two are one type.
    LslStr(Option<Rc<str>>),
    /// `LSL_Vector`.
    Vector(f64, f64, f64),
    /// `LSL_Rotation`.
    Rotation(f64, f64, f64, f64),
    /// `LSL_List`. The `Rc` is the list's identity, the way `migrateOutLists`
    /// keys the data array: two slots holding the same `Rc` are one list and
    /// the second is a `DUPREF`.
    List(Rc<ListData>),
    /// A `System.Array` object. The `Rc` is its identity.
    Array(Rc<ArrayData>),
    /// A `System.String` object. Strings are keyed by content, the way
    /// `migrateOutObjects` compares them: a string of equal content already
    /// in the table is a `DUPREF`, even from a different `Rc`.
    Str(Rc<str>),
}

/// The `object[]` data of one `LSL_List`.
#[derive(Clone, Debug, Default)]
pub struct ListData {
    /// The list's elements, written as an `object[]`.
    pub items: Vec<Encode>,
}

/// One `System.Array` object: an element type code and its items.
#[derive(Clone, Debug)]
pub struct ArrayData {
    /// The element type code, such as `in` or `st[]`. It must be a code
    /// `String2SysType` resolves; `SendObjValue` writes
    /// `SysType2String(array.GetType().GetElementType())`, which is the
    /// element type's code.
    pub code: &'static str,
    /// The array's elements.
    pub items: Vec<Encode>,
}

/// `SendObjValue` and `SendArrays` over one reference table.
///
/// `MigrateOut` sends `ehArgs` first, on the same table the arrays use. Call
/// [`MigrateWriter::send`] for that value before [`MigrateWriter::send_arrays`]
/// to share the table; even an empty `object[]` takes a reference number, so a
/// later `DUPREF` is offset by it.
///
/// After a [`Failure`], the writer's bytes are partial and its tables may be
/// half-filled; do not [`MigrateWriter::finish`] one.
#[derive(Default)]
pub struct MigrateWriter {
    out: Vec<u8>,
    /// `migrateOutObjects`: each object seen and its ident.
    objects: HashMap<ObjKey, i32>,
    /// `migrateOutLists`: each list's data address and the list's ident.
    lists: HashMap<*const (), i32>,
    /// Every registered array and list, kept alive so no other object takes
    /// an address while the tables hold it. Each vector is pushed once per
    /// registration and holds its clones until the writer drops; nothing
    /// reads an entry back, the pin is the use. Strings need no pin: their
    /// table key owns the content.
    pinned_lists: Vec<Rc<ListData>>,
    pinned_arrays: Vec<Rc<ArrayData>>,
    /// Key for the `ObjLslList` wrappers the address tables cannot key.
    /// Only the ident count depends on it.
    synthetic: u32,
    items: u64,
    depth: u64,
}

/// A table key: an object's address, a string's content, or a synthetic
/// object's slot.
#[derive(Clone, PartialEq, Eq, Hash)]
enum ObjKey {
    /// The address of a list's data or an array. The writer's pin vectors
    /// keep each one alive while the table holds its address.
    Addr(*const ()),
    /// A string's content. `migrateOutObjects` is a `Dictionary<object,
    /// int>` and `System.String` compares by value (`XMRInstAbstract.cs`
    /// 1489 and 1640), so two separately allocated strings of equal content
    /// are one entry. The key owns the content and keeps it alive.
    Text(Rc<str>),
    /// An `ObjLslList` wrapper. The C# table keys these under their own
    /// addresses; nothing else can reach them, so a counter stands in and
    /// only the ident count matters.
    Synthetic(u32),
}

impl MigrateWriter {
    /// An empty writer with empty tables.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// `SendObjValue`: write one value onto the shared tables.
    ///
    /// # Errors
    ///
    /// Returns [`Failure::Limit`] when a Ferroan bound trips, and
    /// [`Failure::Object`] when an array's type code is not one
    /// `String2SysType` resolves.
    pub fn send(&mut self, graph: &Encode) -> Result<(), Failure> {
        self.bump_items()?;
        match graph {
            Encode::Null => self.push_tag(TAG_NULL),
            Encode::Bool(value) => {
                self.push_tag(TAG_SYSBOOL)?;
                self.push_byte(u8::from(*value))
            }
            Encode::Char(value) => {
                // ReadChar raises ArgumentException on four UTF-8 bytes:
                // the code point does not fit one System.Char. Refuse it
                // before the tag, so the blob never holds it. Four UTF-8
                // bytes are exactly the code points past U+FFFF, the last
                // one UTF-16 holds.
                if u32::from(*value) > 0xFFFF {
                    return Err(Failure::Object(format!(
                        "char U+{:04X} does not fit a System.Char",
                        u32::from(*value)
                    )));
                }
                let mut raw = [0u8; 4];
                let text = value.encode_utf8(&mut raw);
                self.push_tag(TAG_SYSCHAR)?;
                self.push_bytes(text.as_bytes())
            }
            Encode::Int(value) => {
                self.push_tag(TAG_SYSINT)?;
                self.push_i32(*value)
            }
            Encode::Float(value) => {
                self.push_tag(TAG_SYSFLOAT)?;
                self.push_bytes(value.to_bits().to_le_bytes().as_slice())
            }
            Encode::Double(value) => {
                self.push_tag(TAG_SYSDOUB)?;
                self.push_u64(value.to_bits())
            }
            Encode::LslInt(value) => {
                self.push_tag(TAG_LSLINT)?;
                self.push_i32(*value)
            }
            Encode::LslFloat(value) => {
                self.push_tag(TAG_LSLFLOAT)?;
                self.push_u64(value.to_bits())
            }
            Encode::LslStr(inner) => {
                // `SendObjValue` tests `LSL_Key` before `LSL_String`, and the
                // two are one type, so every string object leaves as a key.
                // The inner value is sent recursively and can be null
                // (`XMRInstAbstract.cs` 1555), so both branches charge it:
                // the reader charges it too (`read_lsl_string`).
                self.push_tag(TAG_LSLKEY)?;
                self.bump_items()?;
                match inner {
                    None => self.push_tag(TAG_NULL),
                    Some(text) => self.write_string(text),
                }
            }
            Encode::Vector(x, y, z) => {
                self.push_tag(TAG_LSLVEC)?;
                self.push_u64(x.to_bits())?;
                self.push_u64(y.to_bits())?;
                self.push_u64(z.to_bits())
            }
            Encode::Rotation(x, y, z, s) => {
                self.push_tag(TAG_LSLROT)?;
                self.push_u64(x.to_bits())?;
                self.push_u64(y.to_bits())?;
                self.push_u64(z.to_bits())?;
                self.push_u64(s.to_bits())
            }
            Encode::List(data) => {
                self.enter()?;
                let result = self.send_list(data);
                self.leave();
                result
            }
            Encode::Array(data) => {
                self.enter()?;
                let result = self.send_array(data);
                self.leave();
                result
            }
            Encode::Str(text) => self.write_string(text),
        }
    }

    /// `SendArrays`: the eleven slot arrays, in [`GlobalArray::ALL`] order.
    ///
    /// `None` is a null slot: `SendObjValue` writes a null tag and the reader
    /// substitutes an empty array of the slot type. `Some(data)` writes the
    /// field's array object: its element code must be one the pin's slot cast
    /// accepts — the slot's own code, or, for the objects slot, any reference
    /// array covariant with `object[]` — and the array takes a reference
    /// number the way the field's array object does.
    /// The array is keyed by its `Rc` on the same table an `Encode::Array`
    /// uses, so a slot that is the same object as an array written earlier —
    /// an element or another slot — is a `DUPREF`, the way `SendArrays` sends
    /// each field's own array through `SendObjValue` (`XMRInstAbstract.cs`
    /// 163).
    ///
    /// # Errors
    ///
    /// As [`MigrateWriter::send`], and [`Failure::Object`] when a slot's
    /// element code is not the slot's.
    pub fn send_arrays(&mut self, slots: [Option<&Rc<ArrayData>>; 11]) -> Result<(), Failure> {
        for (array, slot) in GlobalArray::ALL.iter().zip(slots) {
            // The slot's tag is a value of its own, the way `read_one` counts
            // it, so a blob at the item cap reads back.
            self.bump_items()?;
            let Some(data) = slot else {
                self.push_tag(TAG_NULL)?;
                continue;
            };
            self.enter()?;
            let result = self.send_slot(*array, data);
            self.leave();
            result?;
        }
        Ok(())
    }

    /// The bytes written so far.
    #[must_use]
    pub fn finish(self) -> Vec<u8> {
        self.out
    }

    /// One `list`: the wrapper takes an ident, then its `object[]` data takes
    /// the next, the way `SendObjValue` registers the `ObjLslList` before it
    /// sends the data.
    fn send_list(&mut self, data: &Rc<ListData>) -> Result<(), Failure> {
        let addr = Rc::as_ptr(data).cast::<()>();
        if let Some(ident) = self.lists.get(&addr).copied() {
            self.push_tag(TAG_DUPREF)?;
            return self.push_i32(ident);
        }
        let synthetic = self.synthetic;
        self.synthetic = self.synthetic.saturating_add(1);
        let list_ident = self.register(ObjKey::Synthetic(synthetic))?;
        self.lists.insert(addr, list_ident);
        self.pinned_lists.push(data.clone());
        self.push_tag(TAG_LSLLIST)?;
        // The data array is a value of its own, the way RecvObjValue reads
        // it: one item, one depth, one ident.
        self.bump_items()?;
        self.enter()?;
        let result = self.send_list_data(addr, data);
        self.leave();
        result
    }

    /// The `object[]` data of one list.
    fn send_list_data(&mut self, addr: *const (), data: &ListData) -> Result<(), Failure> {
        let key = ObjKey::Addr(addr);
        if self.objects.contains_key(&key) {
            // The data address is new with this list: nothing else can reach
            // it. Refuse rather than write a wrong stream.
            return Err(Failure::Invalid {
                messages: vec!["list data".to_string()],
            });
        }
        self.register(key)?;
        self.push_tag(TAG_SYSARRAY)?;
        self.push_dotnet_string(b"ob")?;
        self.push_count(data.items.len())?;
        for item in &data.items {
            self.send(item)?;
        }
        Ok(())
    }

    /// One `System.Array` object, registered before its body so a
    /// self-reference is a `DUPREF`.
    fn send_array(&mut self, data: &Rc<ArrayData>) -> Result<(), Failure> {
        if !known_type(data.code) {
            return Err(Failure::Object(format!("type code {}", data.code)));
        }
        self.send_registered_array(data)
    }

    /// One slot: the field's array object. Its element code must be one the
    /// pin's slot cast accepts — `RecvArrays` casts each slot to the field's
    /// array type (`XMRInstAbstract.cs` 230 for the objects slot), and a
    /// reference conversion is what the cast is: the objects slot takes the
    /// reference arrays covariant with `object[]`, so a `string[]` in
    /// `iarObjects` leaves as a `string[]` and comes back one. The body is
    /// written the way `SendObjValue` writes the field's own array, so the
    /// same `Rc` seen earlier is a `DUPREF`.
    fn send_slot(&mut self, array: GlobalArray, data: &Rc<ArrayData>) -> Result<(), Failure> {
        if !reference_assigns(data.code, element_code(array)) {
            return Err(Failure::Object(format!(
                "slot {} takes {}, not {}",
                array.type_name(),
                element_code(array),
                data.code
            )));
        }
        self.send_registered_array(data)
    }

    /// The array body, registered by its `Rc` so a second sight of the same
    /// object — an `Encode::Array` element, another slot or this slot again —
    /// is a `DUPREF`.
    fn send_registered_array(&mut self, data: &Rc<ArrayData>) -> Result<(), Failure> {
        let key = ObjKey::Addr(Rc::as_ptr(data).cast::<()>());
        if let Some(ident) = self.objects.get(&key).copied() {
            self.push_tag(TAG_DUPREF)?;
            return self.push_i32(ident);
        }
        self.register(key)?;
        self.pinned_arrays.push(data.clone());
        self.push_tag(TAG_SYSARRAY)?;
        self.push_dotnet_string(data.code.as_bytes())?;
        self.push_count(data.items.len())?;
        for item in &data.items {
            if !write_fits(data.code, item) {
                return Err(Failure::Object(format!("element in {}[]", data.code)));
            }
            // The pinned sender serializes the value `Array.SetValue`
            // stored, read back with `array.GetValue(i)`
            // (`XMRInstAbstract.cs` 1673): the widened primitive, or the
            // default a null became. The element as given would write the
            // `char` tag or a null tag the sender never writes.
            let stored = stored_element(data.code, item);
            self.send(&stored)?;
        }
        Ok(())
    }

    /// A `System.String` object: a `DUPREF` when the table holds a string of
    /// equal content, else a `SYSSTR` and a new ident. The pin's dictionary
    /// compares strings by value, so content is the key, not the address.
    fn write_string(&mut self, text: &Rc<str>) -> Result<(), Failure> {
        let key = ObjKey::Text(text.clone());
        if let Some(ident) = self.objects.get(&key).copied() {
            self.push_tag(TAG_DUPREF)?;
            return self.push_i32(ident);
        }
        self.register(key)?;
        self.push_tag(TAG_SYSSTR)?;
        self.push_dotnet_string(text.as_bytes())
    }

    /// `migrateOutObjects.Count`, then the new entry.
    fn register(&mut self, key: ObjKey) -> Result<i32, Failure> {
        let ident = match i32::try_from(self.objects.len()) {
            Ok(ident) => ident,
            // The item cap runs before any registration, and each entry
            // accompanies one, so the table stays under the cap. This is
            // unreachable; refuse rather than write a wrong ident.
            Err(_) => {
                return Err(Failure::Invalid {
                    messages: vec!["reference table".to_string()],
                });
            }
        };
        self.objects.insert(key, ident);
        Ok(ident)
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

    /// A length the writer stores as an `int`.
    fn push_count(&mut self, count: usize) -> Result<(), Failure> {
        let value = match i32::try_from(count) {
            Ok(value) => value,
            // Every element costs one value, and the item cap runs first, so
            // a count past an int cannot reach here.
            Err(_) => return Err(Failure::Object("array length".to_string())),
        };
        self.push_i32(value)
    }

    /// A .NET string: the seven-bit length, then the UTF-8 bytes, the way
    /// `BinaryWriter.Write(string)` does.
    fn push_dotnet_string(&mut self, text: &[u8]) -> Result<(), Failure> {
        let len = u64::try_from(text.len()).unwrap_or(u64::MAX);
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
        let mut value = len;
        loop {
            let byte = u8::try_from(value & 0x7f).unwrap_or(0x7f);
            value >>= 7;
            if value == 0 {
                self.push_byte(byte)?;
                break;
            }
            self.push_byte(byte | 0x80)?;
        }
        self.push_bytes(text)
    }

    /// Refuse before a write would carry the blob past [`MIGRATE_BYTES`], the
    /// most bytes [`crate::MigrateReader::new`] accepts.
    fn room(&self, extra: usize) -> Result<(), Failure> {
        let total = u64::try_from(self.out.len())
            .unwrap_or(u64::MAX)
            .saturating_add(u64::try_from(extra).unwrap_or(u64::MAX));
        if total > MIGRATE_BYTES {
            refuse(
                YENGINE_MIGRATE_BYTES,
                Kind::Hard,
                MIGRATE_BYTES,
                total,
                "yengine.migrate",
            );
            return Err(Failure::Limit {
                id: YENGINE_MIGRATE_BYTES,
            });
        }
        Ok(())
    }

    fn push_tag(&mut self, tag: u8) -> Result<(), Failure> {
        self.push_byte(tag)
    }

    fn push_byte(&mut self, byte: u8) -> Result<(), Failure> {
        self.room(1)?;
        self.out.push(byte);
        Ok(())
    }

    fn push_bytes(&mut self, bytes: &[u8]) -> Result<(), Failure> {
        self.room(bytes.len())?;
        self.out.extend_from_slice(bytes);
        Ok(())
    }

    fn push_i32(&mut self, value: i32) -> Result<(), Failure> {
        self.push_bytes(value.to_le_bytes().as_slice())
    }

    fn push_u64(&mut self, bits: u64) -> Result<(), Failure> {
        self.push_bytes(bits.to_le_bytes().as_slice())
    }

    /// One raw byte, the way `MigrateOutEventHandler` writes the migration
    /// version and the constant 16 (`XMRInstCapture.cs` 225-232), the two
    /// lead bytes of the snapshot blob.
    pub(crate) fn write_byte(&mut self, byte: u8) -> Result<(), Failure> {
        self.push_byte(byte)
    }

    /// `mow.Write(doGblInit)` (`XMRInstAbstract.cs` 1490): the one-byte
    /// `System.Boolean`.
    pub(crate) fn write_flag(&mut self, value: bool) -> Result<(), Failure> {
        self.push_byte(u8::from(value))
    }

    /// `mow.Write(stateCode)` and `mow.Write((int)eventCode)`
    /// (`XMRInstAbstract.cs` 1491-1492), and the marker's `int` at 1499:
    /// four little-endian bytes.
    pub(crate) fn write_int(&mut self, value: i32) -> Result<(), Failure> {
        self.push_i32(value)
    }

    /// `mow.Write(string)`: the seven-bit UTF-8 byte count, then the bytes,
    /// [`MigrateWriter::push_dotnet_string`]'s shape and bound — the raw
    /// write, with none of the [`MigrateWriter::write_string`] `SYSSTR`
    /// sender's table semantics, because `MigrateOut` writes the
    /// `**newStateCode**` marker and the empty closing string with it
    /// (`XMRInstAbstract.cs` 1496-1507) and the reference table never sees
    /// them.
    pub(crate) fn write_raw_string(&mut self, text: &str) -> Result<(), Failure> {
        self.push_dotnet_string(text.as_bytes())
    }
}

/// Write the eleven `SendArrays` slots and nothing else, the blob
/// [`crate::read_migrate_arrays`] reads.
///
/// # Errors
///
/// As [`MigrateWriter::send_arrays`].
pub fn write_migrate_arrays(slots: [Option<&Rc<ArrayData>>; 11]) -> Result<Vec<u8>, Failure> {
    let mut writer = MigrateWriter::new();
    writer.send_arrays(slots)?;
    Ok(writer.finish())
}

/// Whether `value` is one `Array.SetValue` stores in an element of type
/// `code`, the check the pin's reader makes at `XMRInstAbstract.cs` 1927:
/// an exact primitive, a widening the runtime allows (`char` to `int`,
/// `float` and `double`; `int` to `float` and `double`; `float` to
/// `double`), null — the default of a value-type array, or null in a
/// reference array — and reference assignability. A probe on .NET 10.0.14
/// confirmed each rule. The reader models the same rules in `codec.rs`
/// (`store_element`).
fn write_fits(code: &str, value: &Encode) -> bool {
    if code == "ob" {
        return true;
    }
    match value {
        Encode::Null => true,
        Encode::Bool(_) => code == "bo",
        // A `char` past U+FFFF is not a `System.Char` the pinned runtime
        // holds, so it fits nowhere, a widened array included.
        Encode::Char(value) => {
            u32::from(*value) <= 0xFFFF && matches!(code, "ch" | "in" | "fl" | "do")
        }
        Encode::Int(_) => matches!(code, "in" | "fl" | "do"),
        Encode::Float(_) => matches!(code, "fl" | "do"),
        Encode::Double(_) => code == "do",
        Encode::Vector(_, _, _) => code == "ve",
        Encode::Rotation(_, _, _, _) => code == "ro",
        Encode::List(_) => code == "li",
        Encode::Str(_) => code == "st",
        Encode::LslStr(_) | Encode::LslInt(_) | Encode::LslFloat(_) => false,
        Encode::Array(data) => array_assigns(data.code, code),
    }
}

/// The value `Array.SetValue` stores in an element of type `code`: the
/// widened primitive, or the default a null became. The pin's sender reads
/// the typed array back (`array.GetValue(i)`, `XMRInstAbstract.cs` 1673)
/// and serializes that value, so a `char` in an `int[]` leaves as the
/// stored `int` — `0c 41 00 00 00` for `'A'`, not the `SYSCHAR` — and a
/// null in a value-type array leaves as the stored default. A value the
/// element code takes unchanged, and every value an `object[]` holds,
/// leaves as given; the runtime stores those unchanged. `write_fits` runs
/// first, so the combinations that reach the widening arms are the ones
/// `SetValue` widens. The reader's `store_element` and `exact_or_widen`
/// model the same stored value.
fn stored_element(code: &str, value: &Encode) -> Encode {
    match value {
        Encode::Null => match code {
            "bo" => Encode::Bool(false),
            "ch" => Encode::Char('\0'),
            "do" => Encode::Double(0.0),
            "fl" => Encode::Float(0.0),
            "in" => Encode::Int(0),
            // `default(Quaternion)` is zero, not `Quaternion.Identity`.
            "ro" => Encode::Rotation(0.0, 0.0, 0.0, 0.0),
            "ve" => Encode::Vector(0.0, 0.0, 0.0),
            _ => Encode::Null,
        },
        Encode::Char(value) => {
            // `RuntimeHelpers.CanPrimitiveWiden`: char widens to int,
            // float and double. `write_fits` refused the code points past
            // U+FFFF, so the widened value always fits.
            let code_point = u32::from(*value);
            match code {
                "in" => match i32::try_from(code_point) {
                    Ok(stored) => Encode::Int(stored),
                    // Unreachable: a Rust char is at most U+10FFFF. The
                    // char leaves as it is and `send` refuses it.
                    Err(_) => Encode::Char(*value),
                },
                "fl" => Encode::Float(code_point as f32),
                "do" => Encode::Double(f64::from(code_point)),
                _ => Encode::Char(*value),
            }
        }
        Encode::Int(value) => match code {
            "fl" => Encode::Float(*value as f32),
            "do" => Encode::Double(f64::from(*value)),
            _ => Encode::Int(*value),
        },
        Encode::Float(value) => match code {
            "do" => Encode::Double(f64::from(*value)),
            _ => Encode::Float(*value),
        },
        other => other.clone(),
    }
}

/// `Array.SetValue` for an array value: `element` is the element code of
/// the value's own array, so its runtime type is `element[]`, and
/// `location` the type of the place it is stored in. The runtime stores an
/// array value by reference conversion: the same type, the `object`
/// location every array is, or two array types whose element types are
/// reference-convertible — covariance. A value element type blocks the
/// covariance: `int[]` is an `object`, but it is not an `object[]`, and
/// the pin's reader raises `InvalidCastException` at the typed assignment
/// (`XMRInstAbstract.cs` 1927) for the `int[]` in an `object[][]` the
/// first cut of this writer accepted. The reader's `array_assigns` in
/// `codec.rs` models the same rule.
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

/// Whether `code` is a type the runtime holds by reference: the reference
/// classes and every array type, value element type included — an `int[]`
/// is a reference type, it only never converts to `object[]` by
/// covariance.
fn is_reference_code(code: &str) -> bool {
    if !known_type(code) {
        return false;
    }
    code.ends_with("[]") || matches!(code, "de" | "li" | "ob" | "sc" | "st" | "xa")
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::codec::Value;
    use crate::{MigrateReader, migrate_text, read_migrate_arrays};

    /// One slot's array object: the element code the slot takes.
    fn slot(array: GlobalArray, items: Vec<Encode>) -> Rc<ArrayData> {
        let code = match array {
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
        };
        Rc::new(ArrayData { code, items })
    }

    #[test]
    fn eleven_null_slots_are_the_eleven_null_tags() {
        let bytes = write_migrate_arrays([None; 11]).unwrap();
        assert_eq!(bytes, vec![0; 11]);
        let arrays = read_migrate_arrays(&bytes).unwrap();
        assert_eq!(
            migrate_text(&arrays),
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
    fn a_null_slot_and_an_empty_array_differ_on_the_wire() {
        let nulls: [Option<&Rc<ArrayData>>; 11] = [None; 11];
        let null_slot = write_migrate_arrays(nulls).unwrap();
        let empty = slot(GlobalArray::Integers, vec![]);
        let mut arrays_in: [Option<&Rc<ArrayData>>; 11] = [None; 11];
        arrays_in[GlobalArray::Integers.index()] = Some(&empty);
        let empty_slot = write_migrate_arrays(arrays_in).unwrap();
        assert_ne!(null_slot, empty_slot);
        // The reader sees the same empty slot either way.
        let null_text = migrate_text(&read_migrate_arrays(&null_slot).unwrap());
        let empty_text = migrate_text(&read_migrate_arrays(&empty_slot).unwrap());
        assert!(null_text.contains("integers (arr 3 in[])\n"), "{null_text}");
        assert!(
            empty_text.contains("integers (arr 3 in[])\n"),
            "{empty_text}"
        );
    }

    #[test]
    fn a_string_object_leaves_as_a_key_tag() {
        // `SendObjValue` tests `LSL_Key` first and `LSL_Key` is `LSL_String`,
        // so the `LSLSTR` tag is never written. An LSLString is legal only
        // in an object array: string[] holds System.String, not LSLString.
        let objects = slot(
            GlobalArray::Objects,
            vec![
                Encode::LslStr(Some(Rc::from("k"))),
                Encode::Str(Rc::from("p")),
            ],
        );
        let mut slots: [Option<&Rc<ArrayData>>; 11] = [None; 11];
        slots[GlobalArray::Objects.index()] = Some(&objects);
        let bytes = write_migrate_arrays(slots).unwrap();
        let mut expected = vec![0; 5];
        expected.extend([9, 2, b'o', b'b', 2, 0, 0, 0]);
        // The LSLString, then the plain string.
        expected.extend([4, 13, 1, b'k']);
        expected.extend([13, 1, b'p']);
        expected.extend([0; 5]);
        assert_eq!(bytes, expected);
        assert!(!bytes[5..].contains(&7), "the LSLSTR tag is never written");
    }

    #[test]
    fn a_shared_list_is_one_body_and_one_dupref() {
        let shared = Rc::new(ListData {
            items: vec![Encode::LslInt(1)],
        });
        let lists = slot(
            GlobalArray::Lists,
            vec![Encode::List(shared.clone()), Encode::List(shared)],
        );
        let mut slots: [Option<&Rc<ArrayData>>; 11] = [None; 11];
        slots[GlobalArray::Lists.index()] = Some(&lists);
        let bytes = write_migrate_arrays(slots).unwrap();
        let arrays = read_migrate_arrays(&bytes).unwrap();
        let first = arrays.get(GlobalArray::Lists, 0).unwrap();
        let second = arrays.get(GlobalArray::Lists, 1).unwrap();
        // The two slots are one list: the reader's equality is its identity.
        assert_eq!(first, second);
        let Value::List(items) = first else {
            panic!("lists[0] is not a list");
        };
        assert_eq!(items.len(), 1);
    }

    #[test]
    fn a_shared_string_is_one_sysstr_and_duprefs() {
        let shared: Rc<str> = Rc::from("same");
        let strings = slot(
            GlobalArray::Strings,
            vec![
                Encode::Str(shared.clone()),
                Encode::Str(shared.clone()),
                Encode::Str(Rc::from("same")),
            ],
        );
        let mut slots: [Option<&Rc<ArrayData>>; 11] = [None; 11];
        slots[GlobalArray::Strings.index()] = Some(&strings);
        let bytes = write_migrate_arrays(slots).unwrap();
        let arrays = read_migrate_arrays(&bytes).unwrap();
        let Value::Str(first) = arrays.get(GlobalArray::Strings, 0).unwrap() else {
            panic!("strings[0] is not a string");
        };
        let Value::Str(second) = arrays.get(GlobalArray::Strings, 1).unwrap() else {
            panic!("strings[1] is not a string");
        };
        assert_eq!(first, "same");
        assert_eq!(second, "same");
        // One SYSSTR for all three references: the pin's dictionary compares
        // strings by value, so the distinct instance with equal content is a
        // DUPREF, not a second string.
        let sysstr = bytes.iter().filter(|byte| **byte == 13).count();
        assert_eq!(sysstr, 1, "{sysstr}");
    }

    #[test]
    fn an_unknown_type_code_is_refused() {
        let data = Rc::new(ArrayData {
            code: "zz",
            items: vec![],
        });
        let objects = slot(GlobalArray::Objects, vec![Encode::Array(data)]);
        let mut slots: [Option<&Rc<ArrayData>>; 11] = [None; 11];
        slots[GlobalArray::Objects.index()] = Some(&objects);
        match write_migrate_arrays(slots) {
            Err(Failure::Object(message)) => assert!(message.contains("zz"), "{message}"),
            Ok(_) => panic!("expected an object failure"),
            Err(other) => panic!("expected an object failure, got {other}"),
        }
    }

    #[test]
    fn the_item_cap_still_refuses() {
        let count = usize::try_from(MIGRATE_ITEMS).unwrap() + 1;
        let items: Vec<Encode> = std::iter::repeat_n(Encode::Int(0), count).collect();
        let integers = slot(GlobalArray::Integers, items);
        let mut slots: [Option<&Rc<ArrayData>>; 11] = [None; 11];
        slots[GlobalArray::Integers.index()] = Some(&integers);
        match write_migrate_arrays(slots) {
            Err(Failure::Limit { id }) => assert_eq!(id, ferroan_diag::YENGINE_MIGRATE_ITEMS),
            Ok(_) => panic!("expected a limit"),
            Err(other) => panic!("expected a limit, got {other}"),
        }
    }

    #[test]
    fn nested_arrays_stop_at_the_depth_budget() {
        // The objects slot is depth 1, so a chain of 64 nested arrays is the
        // 65th container and past the budget.
        let mut value = Encode::Null;
        for _ in 0..=MIGRATE_DEPTH {
            value = Encode::Array(Rc::new(ArrayData {
                code: "ob",
                items: vec![value],
            }));
        }
        let objects = slot(GlobalArray::Objects, vec![value]);
        let mut slots: [Option<&Rc<ArrayData>>; 11] = [None; 11];
        slots[GlobalArray::Objects.index()] = Some(&objects);
        match write_migrate_arrays(slots) {
            Err(Failure::Limit { id }) => assert_eq!(id, ferroan_diag::YENGINE_MIGRATE_DEPTH),
            Ok(_) => panic!("expected a limit"),
            Err(other) => panic!("expected a limit, got {other}"),
        }
    }

    #[test]
    fn a_string_past_two_mib_is_refused() {
        let long: Rc<str> = Rc::from("a".repeat(usize::try_from(MIGRATE_STRING).unwrap() + 1));
        let strings = slot(GlobalArray::Strings, vec![Encode::Str(long)]);
        let mut slots: [Option<&Rc<ArrayData>>; 11] = [None; 11];
        slots[GlobalArray::Strings.index()] = Some(&strings);
        match write_migrate_arrays(slots) {
            Err(Failure::Limit { id }) => assert_eq!(id, ferroan_diag::YENGINE_MIGRATE_STRING),
            Ok(_) => panic!("expected a limit"),
            Err(other) => panic!("expected a limit, got {other}"),
        }
    }

    #[test]
    fn a_blob_past_eight_mib_is_refused() {
        // Five strings of two MiB each, each with a different first byte:
        // every string is legal on its own, and the table holds all five
        // because strings are keyed by content, so the blob is past the cap.
        let items: Vec<Encode> = (0..5)
            .map(|i| {
                let mut text = "a".repeat(usize::try_from(MIGRATE_STRING).unwrap());
                text.replace_range(0..1, &char::from(b'a' + i).to_string());
                Encode::Str(Rc::from(text))
            })
            .collect();
        let strings = slot(GlobalArray::Strings, items);
        let mut slots: [Option<&Rc<ArrayData>>; 11] = [None; 11];
        slots[GlobalArray::Strings.index()] = Some(&strings);
        match write_migrate_arrays(slots) {
            Err(Failure::Limit { id }) => assert_eq!(id, ferroan_diag::YENGINE_MIGRATE_BYTES),
            Ok(_) => panic!("expected a limit"),
            Err(other) => panic!("expected a limit, got {other}"),
        }
    }

    #[test]
    fn a_lead_value_shares_the_tables() {
        // The lead value takes reference 0 (its array) and 1 (its string);
        // the list's string is then a DUPREF of the lead's, the way
        // `after-empty` shares one list and its string.
        let shared: Rc<str> = Rc::from("s");
        let mut writer = MigrateWriter::new();
        let lead = Encode::Array(Rc::new(ArrayData {
            code: "ob",
            items: vec![Encode::Str(shared.clone())],
        }));
        writer.send(&lead).unwrap();
        let list = Rc::new(ListData {
            items: vec![Encode::LslInt(1), Encode::Str(shared)],
        });
        let lists = slot(GlobalArray::Lists, vec![Encode::List(list.clone())]);
        let objects = slot(GlobalArray::Objects, vec![Encode::List(list)]);
        let mut slots: [Option<&Rc<ArrayData>>; 11] = [None; 11];
        slots[GlobalArray::Lists.index()] = Some(&lists);
        slots[GlobalArray::Objects.index()] = Some(&objects);
        writer.send_arrays(slots).unwrap();
        let bytes = writer.finish();
        // The list body ends in DUPREF 1, the lead's string.
        let body: Vec<u8> = vec![
            5, 9, 2, b'o', b'b', 2, 0, 0, 0, 3, 1, 0, 0, 0, 15, 1, 0, 0, 0,
        ];
        let window = bytes
            .windows(body.len())
            .any(|window| window == body.as_slice());
        assert!(window, "{bytes:?}");
        let mut reader = MigrateReader::new(&bytes).unwrap();
        reader.read_value().unwrap();
        reader.read_arrays().unwrap();
        assert_eq!(reader.position(), bytes.len());
        let arrays = reader.into_arrays().unwrap();
        let Value::List(items) = arrays.get(GlobalArray::Lists, 0).unwrap() else {
            panic!("lists[0] is not a list");
        };
        assert_eq!(items.get(0), Some(Value::LslInt(1)));
        assert_eq!(items.get(1), Some(Value::Str("s")));
    }

    #[test]
    fn a_slot_array_shared_with_an_element_is_one_dupref() {
        // The oracle's shared-array case: the same Rc in the objects slot's
        // element and in the strings slot is one array. The second sight is a
        // DUPREF, and the reader returns one array for both slots.
        let shared = slot(GlobalArray::Strings, vec![Encode::Str(Rc::from("x"))]);
        let objects = slot(GlobalArray::Objects, vec![Encode::Array(shared.clone())]);
        let mut slots: [Option<&Rc<ArrayData>>; 11] = [None; 11];
        slots[GlobalArray::Objects.index()] = Some(&objects);
        slots[GlobalArray::Strings.index()] = Some(&shared);
        let bytes = write_migrate_arrays(slots).unwrap();
        // Two SYSARRAY tags: the objects slot and the shared array. The
        // strings slot is the DUPREF, not a third array.
        let sysarray = bytes.iter().filter(|byte| **byte == 9).count();
        assert_eq!(sysarray, 2, "{sysarray}");
        let arrays = read_migrate_arrays(&bytes).unwrap();
        let strings = arrays.get(GlobalArray::Strings, 0).unwrap();
        let Value::Array { items, .. } = arrays.get(GlobalArray::Objects, 0).unwrap() else {
            panic!("objects[0] is not an array");
        };
        let element = items.get(0).unwrap();
        assert_eq!(strings, element);
    }

    #[test]
    fn a_slot_array_with_the_wrong_element_code_is_refused() {
        // The pin's RecvArrays casts each slot to its own type; a slot whose
        // array carries another element code is refused before it is written.
        let wrong = Rc::new(ArrayData {
            code: "in",
            items: vec![Encode::Int(1)],
        });
        let mut slots: [Option<&Rc<ArrayData>>; 11] = [None; 11];
        slots[GlobalArray::Strings.index()] = Some(&wrong);
        match write_migrate_arrays(slots) {
            Err(Failure::Object(message)) => assert!(message.contains("iarStrings"), "{message}"),
            Ok(_) => panic!("expected an object failure"),
            Err(other) => panic!("expected an object failure, got {other}"),
        }
    }

    #[test]
    fn a_string_in_an_integer_slot_is_refused() {
        // The pin's reader stores elements with Array.SetValue, which raises
        // on a string in an int[]; the fixture's string-in-int-array case
        // captures the refusal, and the writer refuses it before the tag.
        let integers = slot(
            GlobalArray::Integers,
            vec![Encode::Int(1), Encode::Str(Rc::from("x"))],
        );
        let mut slots: [Option<&Rc<ArrayData>>; 11] = [None; 11];
        slots[GlobalArray::Integers.index()] = Some(&integers);
        match write_migrate_arrays(slots) {
            Err(Failure::Object(message)) => assert!(message.contains("element"), "{message}"),
            Ok(_) => panic!("expected an object failure"),
            Err(other) => panic!("expected an object failure, got {other}"),
        }
    }

    #[test]
    fn an_lsl_string_in_a_string_slot_is_refused() {
        // string[] holds System.String; an LSLString raises at SetValue (a
        // probe confirmed the InvalidCastException).
        let strings = slot(
            GlobalArray::Strings,
            vec![Encode::LslStr(Some(Rc::from("x")))],
        );
        let mut slots: [Option<&Rc<ArrayData>>; 11] = [None; 11];
        slots[GlobalArray::Strings.index()] = Some(&strings);
        match write_migrate_arrays(slots) {
            Err(Failure::Object(message)) => assert!(message.contains("element"), "{message}"),
            Ok(_) => panic!("expected an object failure"),
            Err(other) => panic!("expected an object failure, got {other}"),
        }
    }

    #[test]
    fn a_char_widens_into_an_integer_slot() {
        // Array.SetValue widens char to int, float and double; the pin's
        // reader stores the widened value, so the writer accepts it. The
        // pin's sender reads the typed array back (XMRInstAbstract.cs
        // 1673) and serializes the stored int: the element leaves as the
        // SYSINT 65 the pinned sender wrote (0c 41 00 00 00), not as the
        // SYSCHAR the widened input carried.
        let integers = slot(GlobalArray::Integers, vec![Encode::Char('A')]);
        let mut slots: [Option<&Rc<ArrayData>>; 11] = [None; 11];
        slots[GlobalArray::Integers.index()] = Some(&integers);
        let bytes = write_migrate_arrays(slots).unwrap();
        let arrays = read_migrate_arrays(&bytes).unwrap();
        assert_eq!(arrays.get(GlobalArray::Integers, 0), Some(Value::I32(65)));
        // The integers slot is the fourth: three null tags, then the SYSARRAY
        // header and count, then the stored element.
        let element = &bytes[11..16];
        assert_eq!(element, &[0x0c, 0x41, 0x00, 0x00, 0x00], "{bytes:?}");
        assert!(!bytes.contains(&TAG_SYSCHAR), "{bytes:?}");
    }

    #[test]
    fn a_widened_element_leaves_as_the_stored_value() {
        // The same rule for every widening SetValue allows: char to float
        // and double, int to float and double, float to double. The nested
        // arrays ride an object slot; the element code is the array's own.
        let floats = Rc::new(ArrayData {
            code: "fl",
            items: vec![Encode::Char('A'), Encode::Int(7), Encode::Float(1.5)],
        });
        let doubles = Rc::new(ArrayData {
            code: "do",
            items: vec![Encode::Char('A'), Encode::Int(7), Encode::Float(1.5)],
        });
        let objects = slot(
            GlobalArray::Objects,
            vec![Encode::Array(floats), Encode::Array(doubles)],
        );
        let mut slots: [Option<&Rc<ArrayData>>; 11] = [None; 11];
        slots[GlobalArray::Objects.index()] = Some(&objects);
        let bytes = write_migrate_arrays(slots).unwrap();
        // No SYSCHAR tag: every widened element left as its stored value.
        assert!(!bytes.contains(&TAG_SYSCHAR), "{bytes:?}");
        let arrays = read_migrate_arrays(&bytes).unwrap();
        let Value::Array { items, .. } = arrays.get(GlobalArray::Objects, 0).unwrap() else {
            panic!("objects[0] is not an array");
        };
        assert_eq!(items.get(0), Some(Value::F32(65.0f32.to_bits())));
        assert_eq!(items.get(1), Some(Value::F32(7.0f32.to_bits())));
        assert_eq!(items.get(2), Some(Value::F32(1.5f32.to_bits())));
        let Value::Array { items, .. } = arrays.get(GlobalArray::Objects, 1).unwrap() else {
            panic!("objects[1] is not an array");
        };
        assert_eq!(items.get(0), Some(Value::F64(65.0f64.to_bits())));
        assert_eq!(items.get(1), Some(Value::F64(7.0f64.to_bits())));
        assert_eq!(items.get(2), Some(Value::F64(1.5f64.to_bits())));
    }

    #[test]
    fn an_int_array_is_not_an_object_array() {
        // The reviewer's case: an int[] in an object[][]. Array covariance
        // needs a reference element type, and int is not one, so the
        // pin's SetValue raises InvalidCastException (XMRInstAbstract.cs
        // 1927) on those bytes; the writer refuses the structure before
        // it writes them.
        let jagged = Rc::new(ArrayData {
            code: "ob[]",
            items: vec![Encode::Array(Rc::new(ArrayData {
                code: "in",
                items: vec![Encode::Int(1)],
            }))],
        });
        let objects = slot(GlobalArray::Objects, vec![Encode::Array(jagged)]);
        let mut slots: [Option<&Rc<ArrayData>>; 11] = [None; 11];
        slots[GlobalArray::Objects.index()] = Some(&objects);
        match write_migrate_arrays(slots) {
            Err(Failure::Object(message)) => assert!(message.contains("element"), "{message}"),
            Ok(_) => panic!("expected an object failure"),
            Err(other) => panic!("expected an object failure, got {other}"),
        }
    }

    #[test]
    fn a_reference_array_is_covariant_into_an_object_array() {
        // The covariance the runtime does allow: a string[] is an object[],
        // and an int[][] is an object[] (its element int[] is a reference
        // type). Both fit the object[][] the pin's SetValue accepts.
        let strings = Rc::new(ArrayData {
            code: "st",
            items: vec![Encode::Str(Rc::from("y"))],
        });
        let inner = Rc::new(ArrayData {
            code: "ob[]",
            items: vec![Encode::Array(strings)],
        });
        let integers = Rc::new(ArrayData {
            code: "in[]",
            items: vec![Encode::Array(Rc::new(ArrayData {
                code: "in",
                items: vec![Encode::Int(2)],
            }))],
        });
        let objects = slot(
            GlobalArray::Objects,
            vec![Encode::Array(inner), Encode::Array(integers)],
        );
        let mut slots: [Option<&Rc<ArrayData>>; 11] = [None; 11];
        slots[GlobalArray::Objects.index()] = Some(&objects);
        let bytes = write_migrate_arrays(slots).unwrap();
        let arrays = read_migrate_arrays(&bytes).unwrap();
        let Value::Array { items, .. } = arrays.get(GlobalArray::Objects, 0).unwrap() else {
            panic!("objects[0] is not an array");
        };
        let Value::Array { code, .. } = items.get(0).unwrap() else {
            panic!("objects[0][0] is not an array");
        };
        assert_eq!(code, "st");
        let Value::Array { items, .. } = arrays.get(GlobalArray::Objects, 1).unwrap() else {
            panic!("objects[1] is not an array");
        };
        // The element of the int[][] is the int[], and its element is the
        // stored int.
        let Value::Array { code, items } = items.get(0).unwrap() else {
            panic!("objects[1][0] is not an array");
        };
        assert_eq!(code, "in");
        assert_eq!(items.get(0), Some(Value::I32(2)));
    }

    #[test]
    fn a_string_array_slot_is_the_objects_slot() {
        // The reviewer's other direction: RecvArrays casts the objects slot
        // with (object[])recver() (XMRInstAbstract.cs 230), and array
        // covariance lets a string[] pass that cast, so the pinned sender
        // writes the slot as a string[] and the pinned reader restores it
        // with its string-array type intact. The writer takes the slot.
        let strings = Rc::new(ArrayData {
            code: "st",
            items: vec![Encode::Str(Rc::from("x"))],
        });
        let mut slots: [Option<&Rc<ArrayData>>; 11] = [None; 11];
        slots[GlobalArray::Objects.index()] = Some(&strings);
        let bytes = write_migrate_arrays(slots).unwrap();
        // The slot leaves as the string[] itself: SYSARRAY "st".
        assert!(
            bytes.starts_with(&[0; 5]),
            "the five slots before it are null: {bytes:?}"
        );
        assert_eq!(&bytes[5..9], &[TAG_SYSARRAY, 2, b's', b't'], "{bytes:?}");
        let arrays = read_migrate_arrays(&bytes).unwrap();
        // The slot is the string[] itself: its first element is the string.
        assert_eq!(arrays.get(GlobalArray::Objects, 0), Some(Value::Str("x")));
        assert_eq!(
            migrate_text(&arrays),
            "\
arrays (arr 0 xa[])
chars (arr 1 ch[])
floats (arr 2 do[])
integers (arr 3 in[])
lists (arr 4 li[])
objects (arr 5 st[] (str 6 \"x\"))
rotations (arr 7 ro[])
strings (arr 8 st[])
vectors (arr 9 ve[])
sdt-objects (arr 10 sc[])
sdt-interfaces (arr 11 de[][])
",
            "{}",
            migrate_text(&arrays)
        );
    }

    #[test]
    fn an_object_array_is_not_a_string_array() {
        // The cast at XMRInstAbstract.cs 249 is to string[]: an object[]
        // does not reference-convert to it, so the strings slot keeps its
        // exact element code.
        let objects = Rc::new(ArrayData {
            code: "ob",
            items: vec![Encode::Str(Rc::from("x"))],
        });
        let mut slots: [Option<&Rc<ArrayData>>; 11] = [None; 11];
        slots[GlobalArray::Strings.index()] = Some(&objects);
        match write_migrate_arrays(slots) {
            Err(Failure::Object(message)) => assert!(message.contains("iarStrings"), "{message}"),
            Ok(_) => panic!("expected an object failure"),
            Err(other) => panic!("expected an object failure, got {other}"),
        }
    }

    #[test]
    fn a_null_is_the_default_of_a_value_slot() {
        // Array.SetValue stores null in a value-type array as its default;
        // the pin's reader does the same, so the writer accepts it. The
        // pin's sender reads the array back and writes the stored default,
        // so the null leaves as the SYSINT 0, not as a null tag.
        let integers = slot(GlobalArray::Integers, vec![Encode::Null, Encode::Int(5)]);
        let mut slots: [Option<&Rc<ArrayData>>; 11] = [None; 11];
        slots[GlobalArray::Integers.index()] = Some(&integers);
        let bytes = write_migrate_arrays(slots).unwrap();
        let arrays = read_migrate_arrays(&bytes).unwrap();
        assert_eq!(arrays.get(GlobalArray::Integers, 0), Some(Value::I32(0)));
        assert_eq!(arrays.get(GlobalArray::Integers, 1), Some(Value::I32(5)));
        // The stored default leaves as the SYSINT 0 the pinned sender
        // writes; the three null slot tags before it stay.
        assert_eq!(&bytes[11..16], &[0x0c, 0x00, 0x00, 0x00, 0x00], "{bytes:?}");
        assert_eq!(&bytes[16..21], &[0x0c, 0x05, 0x00, 0x00, 0x00], "{bytes:?}");
    }

    #[test]
    fn a_char_past_ffff_is_refused() {
        // A Rust char past U+FFFF is not a System.Char the pinned runtime
        // holds, so it fits no array, a widened one included: the element
        // check refuses it. BinaryReader.ReadChar raises ArgumentException
        // on the four UTF-8 bytes; the fixture's char-4byte case captures
        // the refusal on the read side, and a lead value leaves through
        // send, which names the code point.
        let chars = slot(GlobalArray::Chars, vec![Encode::Char('\u{1F980}')]);
        let mut slots: [Option<&Rc<ArrayData>>; 11] = [None; 11];
        slots[GlobalArray::Chars.index()] = Some(&chars);
        match write_migrate_arrays(slots) {
            Err(Failure::Object(message)) => assert!(message.contains("element"), "{message}"),
            Ok(_) => panic!("expected an object failure"),
            Err(other) => panic!("expected an object failure, got {other}"),
        }
        let mut writer = MigrateWriter::new();
        match writer.send(&Encode::Char('\u{1F980}')) {
            Err(Failure::Object(message)) => {
                assert!(message.contains("U+1F980"), "{message}")
            }
            Ok(()) => panic!("expected an object failure"),
            Err(other) => panic!("expected an object failure, got {other}"),
        }
    }

    #[test]
    fn a_null_key_counts_on_both_sides_at_the_cap() {
        // The reader charges a key's inner value, null or not
        // (`read_lsl_string`), and the pin sends it recursively
        // (`XMRInstAbstract.cs` 1555). The writer must charge it too: a blob
        // the writer accepts at the cap is one the reader accepts, and one
        // more null key is refused by both.
        let count = 524_281;
        let items: Vec<Encode> = std::iter::repeat_n(Encode::LslStr(None), count).collect();
        let list = Rc::new(ListData { items });
        let lists = slot(GlobalArray::Lists, vec![Encode::List(list)]);
        let mut slots: [Option<&Rc<ArrayData>>; 11] = [None; 11];
        slots[GlobalArray::Lists.index()] = Some(&lists);
        let bytes = write_migrate_arrays(slots).unwrap();
        let arrays = read_migrate_arrays(&bytes).unwrap();
        let Value::List(items) = arrays.get(GlobalArray::Lists, 0).unwrap() else {
            panic!("lists[0] is not a list");
        };
        assert_eq!(items.len(), 524_281);

        let items: Vec<Encode> = std::iter::repeat_n(Encode::LslStr(None), count + 1).collect();
        let list = Rc::new(ListData { items });
        let lists = slot(GlobalArray::Lists, vec![Encode::List(list)]);
        let mut slots: [Option<&Rc<ArrayData>>; 11] = [None; 11];
        slots[GlobalArray::Lists.index()] = Some(&lists);
        match write_migrate_arrays(slots) {
            Err(Failure::Limit { id }) => {
                assert_eq!(id, ferroan_diag::YENGINE_MIGRATE_ITEMS)
            }
            Ok(_) => panic!("expected a limit"),
            Err(other) => panic!("expected a limit, got {other}"),
        }
    }

    #[test]
    fn an_array_element_must_fit_its_own_code() {
        // An int[] holding a string: the reader's SetValue raises on the
        // element, so the writer refuses it against the array's own code.
        let data = Rc::new(ArrayData {
            code: "in",
            items: vec![Encode::Str(Rc::from("x"))],
        });
        let objects = slot(GlobalArray::Objects, vec![Encode::Array(data)]);
        let mut slots: [Option<&Rc<ArrayData>>; 11] = [None; 11];
        slots[GlobalArray::Objects.index()] = Some(&objects);
        match write_migrate_arrays(slots) {
            Err(Failure::Object(message)) => assert!(message.contains("element"), "{message}"),
            Ok(_) => panic!("expected an object failure"),
            Err(other) => panic!("expected an object failure, got {other}"),
        }
    }
}

// Copyright (c) 2006-2016, openmetaverse.co
// All rights reserved.
//
// - Redistribution and use in source and binary forms, with or without
//   modification, are permitted provided that the following conditions are met:
//
// - Redistributions of source code must retain the above copyright notice, this
//   list of conditions and the following disclaimer.
// - Neither the name of the openmetaverse.co nor the names
//   of its contributors may be used to endorse or promote products derived from
//   this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
// AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
// ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE
// LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
// CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
// SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
// INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
// CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
// ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
// POSSIBILITY OF SUCH DAMAGE.
//
// Written for Ferroan from the C# sources
//   OpenMetaverse.StructuredData/StructuredData.cs (OSD, OSDMap, OSDArray)
//   OpenSim-NGC/libopenmetaverse @ a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b
// This file is a clean rewrite for the MIT relicense (Q405) and contains no
// Aurora Viewer code.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! LLSD (Linden Lab Structured Data): the value type, and readers and writers
//! for its XML, binary and notation forms, byte for byte as OpenMetaverse
//! (the library Tranquillity uses) writes and reads them.
//!
//! [`Llsd`] mirrors OpenMetaverse's `OSD` classes. Maps keep the order their
//! keys were first inserted, like `OSDMap`. The accessors (`as_i32`,
//! `to_string_value` and the rest) are Ferroan's conveniences; their rules
//! are written next to each one.

#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

pub mod binary;
mod date_parse;
mod dotnet;
mod dotnet_uri;
pub mod notation;
mod number;
pub mod xml;
mod xml_encoding;
mod xml_llsd;

use ferroan_diag::{Kind, LLSD_PARSED_BYTES};
use indexmap::IndexMap;
use uuid::Uuid;

pub use binary::{from_binary, from_binary_local, to_binary, to_binary_framed};
pub use notation::{from_notation, to_notation, to_notation_full};
// `OSD.AsString` of a real, reused by ports that model the OSD layer (Q222).
pub use number::format_real;
pub use xml_llsd::{
    from_xml, from_xml_element, to_pretty_xml_string, to_serialized_xml, to_xml, to_xml_formal,
    to_xml_spaced, to_xml_string,
};

/// Why a document could not be read.
#[derive(Debug, thiserror::Error)]
pub enum LlsdError {
    /// The XML itself is not well formed.
    #[error("xml: {0}")]
    Xml(#[from] xml::XmlError),
    /// The document is well formed but is not LLSD that OpenMetaverse reads.
    #[error("invalid llsd: {0}")]
    Invalid(&'static str),
    /// An XML `<binary>` value OpenMetaverse refuses.
    #[error("invalid XML LLSD binary: {0}")]
    InvalidBinary(&'static str),
    /// The input ended inside a value.
    #[error("unexpected end of data")]
    Eof,
    /// The parse would build more than its budget allows (`llsd.parsed-bytes`).
    #[error("parsed llsd larger than its budget")]
    TooLarge,
}

/// An LLSD map. Keys keep their first insertion order, the order
/// `OSDMap` enumerates and therefore the order OpenMetaverse writes.
pub type Map = IndexMap<String, Llsd>;

/// Upper bound on the estimated memory one binary or notation parse may
/// build, whatever the input size (`llsd.parsed-bytes`). Files the viewer
/// wrote itself ([`binary::from_binary_local`]) are held only to the
/// per-byte rule, because a large inventory cache is over this.
pub const MAX_PARSED_BYTES: usize = 128 * 1024 * 1024;

/// Estimated tree bytes a parse may build per input byte. Strings, blobs
/// and reals stay close to their encoded size; small maps and arrays of
/// short values cost the most, and an inventory-shaped document stays well
/// under this.
const ALLOWANCE_PER_INPUT_BYTE: usize = 16;

/// Every parse may build at least this much, so a short document is never
/// refused by the per-byte rule.
const MIN_ALLOWANCE: usize = 64 * 1024;

/// What one value costs where its parent keeps it (an array slot).
pub(crate) const VALUE_COST: usize = size_of::<Llsd>();

/// What one map entry costs besides its key text: the key and the value,
/// counted twice for the map's table and entry storage.
pub(crate) const MAP_ENTRY_COST: usize = 2 * (size_of::<String>() + size_of::<Llsd>());

/// The memory a parse may still build. Each reader charges before it
/// allocates, so a hostile count or length fails before memory is taken.
pub(crate) struct Budget {
    allowance: usize,
    used: usize,
}

impl Budget {
    /// The budget for `len` input bytes from the network: the per-byte
    /// rule, capped at [`MAX_PARSED_BYTES`].
    pub(crate) fn for_input(len: usize) -> Self {
        let allowance = per_byte_allowance(len).min(MAX_PARSED_BYTES);
        Budget { allowance, used: 0 }
    }

    /// The per-byte rule alone, for files the viewer wrote itself.
    pub(crate) fn for_local_input(len: usize) -> Self {
        Budget {
            allowance: per_byte_allowance(len),
            used: 0,
        }
    }

    /// The budget for converting a tree that is already in memory
    /// ([`from_xml_element`]): only the cap, [`MAX_PARSED_BYTES`].
    pub(crate) fn for_tree() -> Self {
        Budget {
            allowance: MAX_PARSED_BYTES,
            used: 0,
        }
    }

    /// Take `bytes` from the budget, or refuse the parse.
    pub(crate) fn charge(&mut self, bytes: usize) -> Result<(), LlsdError> {
        match self.used.checked_add(bytes) {
            Some(total) if total <= self.allowance => {
                self.used = total;
                Ok(())
            }
            other => {
                let observed = other.map_or(u64::MAX, |t| u64::try_from(t).unwrap_or(u64::MAX));
                ferroan_diag::refuse(
                    LLSD_PARSED_BYTES,
                    Kind::Hard,
                    u64::try_from(self.allowance).unwrap_or(u64::MAX),
                    observed,
                    "llsd.parse",
                );
                Err(LlsdError::TooLarge)
            }
        }
    }

    /// What is left to charge.
    #[cfg(test)]
    pub(crate) fn remaining(&self) -> usize {
        self.allowance - self.used
    }

    /// `n` values kept side by side (array slots).
    pub(crate) fn charge_values(&mut self, n: usize) -> Result<(), LlsdError> {
        self.charge(n.saturating_mul(VALUE_COST))
    }

    /// Give back `bytes` charged for a buffer the parse has dropped.
    pub(crate) fn release(&mut self, bytes: usize) {
        self.used = self.used.saturating_sub(bytes);
    }

    /// What is charged now. The difference across building one value is
    /// what that value keeps in charge.
    pub(crate) fn used(&self) -> usize {
        self.used
    }

    /// Run `f` on the UTF-16 code units of `text`, the .NET string the
    /// date, URI and UUID readers walk. The copy is charged before it is
    /// allocated and given back once `f` is done with it.
    pub(crate) fn with_utf16_units<R>(
        &mut self,
        text: &str,
        f: impl FnOnce(&[u16]) -> R,
    ) -> Result<R, LlsdError> {
        let count = text.encode_utf16().count();
        let bytes = count.saturating_mul(size_of::<u16>());
        self.charge(bytes)?;
        let mut units = Vec::with_capacity(count);
        units.extend(text.encode_utf16());
        let result = f(&units);
        drop(units);
        self.release(bytes);
        Ok(result)
    }

    /// Append `add` to `out`, charging any growth of its buffer before the
    /// buffer grows. The buffer at least doubles, so joining many short
    /// pieces stays linear.
    pub(crate) fn push_str(&mut self, out: &mut String, add: &str) -> Result<(), LlsdError> {
        let needed = out.len().saturating_add(add.len());
        if needed > out.capacity() {
            let grown = needed.max(out.capacity().saturating_mul(2));
            self.charge(grown - out.capacity())?;
            out.reserve_exact(grown - out.len());
        }
        out.push_str(add);
        Ok(())
    }

    /// Make room in `v` for `add` more items, charging any growth of its
    /// buffer before the buffer grows, and return the bytes charged. The
    /// buffer at least doubles, so pushing one item at a time stays linear.
    pub(crate) fn reserve<T>(&mut self, v: &mut Vec<T>, add: usize) -> Result<usize, LlsdError> {
        let needed = v.len().saturating_add(add);
        if needed <= v.capacity() {
            return Ok(0);
        }
        let grown = needed.max(v.capacity().saturating_mul(2)).max(4);
        let bytes = (grown - v.capacity()).saturating_mul(size_of::<T>());
        self.charge(bytes)?;
        v.reserve_exact(grown - v.len());
        Ok(bytes)
    }
}

/// The entries of a map a reader is building, with what each value keeps
/// in charge. C# assigns `map[key] = value`, so a repeated key replaces the
/// earlier value in place. The replaced value, the repeated key's copy and
/// that occurrence's entry charge are given back once the new value is in;
/// both values stay charged while both are held.
pub(crate) struct Entries {
    map: Map,
    /// What building each entry's value kept in charge, by entry index.
    kept: Vec<usize>,
    /// What [`Entries::kept`]'s buffer holds in charge.
    kept_charge: usize,
}

impl Entries {
    pub(crate) fn new() -> Self {
        Entries {
            map: Map::new(),
            kept: Vec::new(),
            kept_charge: 0,
        }
    }

    /// Put `value` under `key`. `key_kept` and `value_kept` are what
    /// building each kept in charge; [`MAP_ENTRY_COST`] was charged before
    /// the value was built.
    pub(crate) fn insert(
        &mut self,
        budget: &mut Budget,
        key: String,
        key_kept: usize,
        value: Llsd,
        value_kept: usize,
    ) -> Result<(), LlsdError> {
        match self.map.get_index_of(&key) {
            Some(index) => {
                // The map keeps its first key; the new copy is dropped.
                drop(key);
                if let Some((_, slot)) = self.map.get_index_mut(index) {
                    drop(std::mem::replace(slot, value));
                }
                let earlier = self.kept.get(index).copied().unwrap_or(0);
                budget.release(
                    earlier
                        .saturating_add(MAP_ENTRY_COST)
                        .saturating_add(key_kept),
                );
                if let Some(slot) = self.kept.get_mut(index) {
                    *slot = value_kept;
                }
            }
            None => {
                let grown = budget.reserve(&mut self.kept, 1)?;
                self.kept_charge = self.kept_charge.saturating_add(grown);
                self.kept.push(value_kept);
                self.map.insert(key, value);
            }
        }
        Ok(())
    }

    /// The finished map. The per-entry record is dropped and its charge
    /// given back.
    pub(crate) fn finish(self, budget: &mut Budget) -> Map {
        budget.release(self.kept_charge);
        self.map
    }
}

fn per_byte_allowance(len: usize) -> usize {
    len.saturating_mul(ALLOWANCE_PER_INPUT_BYTE)
        .max(MIN_ALLOWANCE)
}

/// One LLSD value, one variant per `OSDType` that Tranquillity exchanges.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Llsd {
    #[default]
    Undef,
    Boolean(bool),
    Integer(i32),
    Real(f64),
    String(String),
    Uuid(Uuid),
    /// 100-nanosecond ticks since the Unix epoch.
    ///
    /// OpenMetaverse keeps a `DateTime`. The binary form is `TotalSeconds`
    /// as an `f64`, and reading that double back does not restore the same
    /// millisecond, so the value here is the tick count rather than the double.
    Date(i64),
    Uri(String),
    Binary(Vec<u8>),
    Array(Vec<Llsd>),
    Map(Map),
}

/// What a lookup that finds nothing borrows.
static NOTHING: Llsd = Llsd::Undef;

impl Llsd {
    pub fn new_map() -> Self {
        Llsd::Map(Map::new())
    }

    pub fn new_array() -> Self {
        Llsd::Array(Vec::new())
    }

    pub fn is_undef(&self) -> bool {
        matches!(self, Llsd::Undef)
    }

    pub fn is_map(&self) -> bool {
        matches!(self, Llsd::Map(_))
    }

    pub fn is_array(&self) -> bool {
        matches!(self, Llsd::Array(_))
    }

    /// Map lookup; returns `Undef` when missing or not a map.
    pub fn get(&self, key: &str) -> &Llsd {
        match self {
            Llsd::Map(map) => map.get(key).unwrap_or(&NOTHING),
            _ => &NOTHING,
        }
    }

    pub fn has(&self, key: &str) -> bool {
        matches!(self, Llsd::Map(map) if map.contains_key(key))
    }

    /// Array lookup; returns `Undef` when missing or not an array.
    pub fn at(&self, idx: usize) -> &Llsd {
        match self {
            Llsd::Array(items) => items.get(idx).unwrap_or(&NOTHING),
            _ => &NOTHING,
        }
    }

    /// The items of an array; empty for anything else.
    pub fn as_array(&self) -> &[Llsd] {
        match self {
            Llsd::Array(items) => items,
            _ => &[],
        }
    }

    /// The entries of a map, or `None` for anything else.
    pub fn as_map(&self) -> Option<&Map> {
        match self {
            Llsd::Map(map) => Some(map),
            _ => None,
        }
    }

    /// The number of items in an array or entries in a map; 0 otherwise.
    pub fn len(&self) -> usize {
        match self {
            Llsd::Array(items) => items.len(),
            Llsd::Map(map) => map.len(),
            _ => 0,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Insert into a map (converts `Undef` into a map first). On any other
    /// value this does nothing.
    pub fn insert(&mut self, key: impl Into<String>, v: impl Into<Llsd>) {
        if self.is_undef() {
            *self = Llsd::new_map();
        }
        if let Llsd::Map(map) = self {
            map.insert(key.into(), v.into());
        }
    }

    /// Append to an array (converts `Undef` into an array first). On any
    /// other value this does nothing.
    pub fn push(&mut self, v: impl Into<Llsd>) {
        if self.is_undef() {
            *self = Llsd::new_array();
        }
        if let Llsd::Array(items) = self {
            items.push(v.into());
        }
    }

    /// Truth: a true boolean, a non-zero integer or real (NaN counts as
    /// non-zero), or a string other than empty, `0` and `false` in any case.
    /// Everything else is false.
    pub fn as_bool(&self) -> bool {
        match self {
            Llsd::Boolean(b) => *b,
            Llsd::Integer(n) => *n != 0,
            Llsd::Real(r) => *r != 0.0 || r.is_nan(),
            Llsd::String(s) => !(s.is_empty() || s == "0" || s.eq_ignore_ascii_case("false")),
            _ => false,
        }
    }

    /// A signed integer. Reals round half away from zero and saturate (NaN
    /// is 0). Strings are trimmed and read as a whole number, which wraps
    /// to 32 bits, or else as a real, which is truncated and saturates.
    /// Binary is the big-endian first four bytes. Everything else is 0.
    pub fn as_i32(&self) -> i32 {
        match self {
            Llsd::Boolean(b) => i32::from(*b),
            Llsd::Integer(n) => *n,
            Llsd::Real(r) => r.round() as i32,
            Llsd::String(s) => {
                let text = s.trim();
                if let Ok(whole) = text.parse::<i64>() {
                    whole as i32
                } else {
                    text.parse::<f64>().map_or(0, |r| r as i32)
                }
            }
            Llsd::Binary(_) => self.binary_u32() as i32,
            _ => 0,
        }
    }

    /// Unsigned interpretation (used for U32 values packed into integers):
    /// an integer's bits, a real truncated and saturated, a trimmed string
    /// read as an unsigned 64-bit whole number and wrapped to 32 bits, or
    /// binary's big-endian first four bytes. Everything else is 0.
    pub fn as_u32(&self) -> u32 {
        match self {
            Llsd::Boolean(b) => u32::from(*b),
            Llsd::Integer(n) => *n as u32,
            Llsd::Real(r) => *r as u32,
            Llsd::String(s) => s.trim().parse::<u64>().map_or(0, |v| v as u32),
            Llsd::Binary(_) => self.binary_u32(),
            _ => 0,
        }
    }

    /// U64 values are transported as 8-byte binaries by convention: binary
    /// of eight bytes or more reads its first eight big-endian, of four to
    /// seven bytes its first four. An integer is its unsigned 32 bits, a
    /// real is truncated and saturated, and a trimmed string is read as an
    /// unsigned whole number. Everything else is 0.
    pub fn as_u64(&self) -> u64 {
        match self {
            Llsd::Boolean(b) => u64::from(*b),
            Llsd::Integer(n) => u64::from(*n as u32),
            Llsd::Real(r) => *r as u64,
            Llsd::String(s) => s.trim().parse().unwrap_or(0),
            Llsd::Binary(bytes) => match bytes.first_chunk::<8>() {
                Some(eight) => u64::from_be_bytes(*eight),
                None => u64::from(self.binary_u32()),
            },
            _ => 0,
        }
    }

    /// The big-endian first four bytes of a binary value, or 0.
    fn binary_u32(&self) -> u32 {
        match self {
            Llsd::Binary(bytes) => bytes
                .first_chunk::<4>()
                .map_or(0, |b| u32::from_be_bytes(*b)),
            _ => 0,
        }
    }

    /// A real: booleans are 1 and 0, strings are trimmed and parsed, dates
    /// are seconds since the Unix epoch. Everything else is 0.
    pub fn as_f64(&self) -> f64 {
        match self {
            Llsd::Boolean(b) => f64::from(u8::from(*b)),
            Llsd::Integer(n) => f64::from(*n),
            Llsd::Real(r) => *r,
            Llsd::String(s) => s.trim().parse().unwrap_or(0.0),
            Llsd::Date(ticks) => number::ticks_to_seconds(*ticks),
            _ => 0.0,
        }
    }

    pub fn as_f32(&self) -> f32 {
        self.as_f64() as f32
    }

    /// The text of a string or URI; empty for anything else.
    pub fn as_str(&self) -> &str {
        match self {
            Llsd::String(s) | Llsd::Uri(s) => s,
            _ => "",
        }
    }

    /// String conversion following LLSD rules: a true boolean is `true` and
    /// a false one empty, numbers use Rust's shortest text, dates are
    /// `OSDDate.AsString`, and binary is its bytes read as UTF-8 (invalid
    /// bytes replaced). Undef, arrays and maps are empty.
    pub fn to_string_value(&self) -> String {
        match self {
            Llsd::Undef | Llsd::Array(_) | Llsd::Map(_) => String::new(),
            Llsd::Boolean(true) => "true".to_owned(),
            Llsd::Boolean(false) => String::new(),
            Llsd::Integer(n) => n.to_string(),
            Llsd::Real(r) => r.to_string(),
            Llsd::String(s) | Llsd::Uri(s) => s.clone(),
            Llsd::Uuid(u) => u.to_string(),
            Llsd::Date(ticks) => number::format_date(*ticks),
            Llsd::Binary(bytes) => String::from_utf8_lossy(bytes).into_owned(),
        }
    }

    /// OpenMetaverse OSD.AsString conversion for capability-name lookup.
    /// URI text is retained as supplied; absolute URI canonicalization is not
    /// needed for a capability name, which is a relative URI.
    pub fn to_osd_string(&self) -> String {
        match self {
            Llsd::Undef | Llsd::Array(_) | Llsd::Map(_) => String::new(),
            Llsd::Boolean(b) => if *b { "1" } else { "0" }.to_owned(),
            Llsd::Integer(n) => n.to_string(),
            Llsd::Real(r) => number::format_real(*r),
            Llsd::String(s) | Llsd::Uri(s) => s.clone(),
            Llsd::Uuid(u) => u.to_string(),
            Llsd::Date(ticks) => number::format_date(*ticks),
            Llsd::Binary(bytes) => {
                base64::Engine::encode(&base64::engine::general_purpose::STANDARD, bytes)
            }
        }
    }

    /// A UUID, a string holding one in any form the `uuid` crate reads
    /// (surrounding whitespace ignored), or a binary of exactly 16 bytes
    /// taken as the UUID's bytes. Everything else is the nil UUID. (C#'s
    /// `OSDBinary.AsUUID` is `UUID.Zero`; this follows the old crate.)
    pub fn as_uuid(&self) -> Uuid {
        match self {
            Llsd::Uuid(u) => *u,
            Llsd::String(s) => Uuid::parse_str(s.trim()).unwrap_or_default(),
            Llsd::Binary(b) => Uuid::from_slice(b).unwrap_or_default(),
            _ => Uuid::nil(),
        }
    }

    /// The bytes of a binary value, or the UTF-8 bytes of a string; empty
    /// for anything else.
    pub fn as_binary(&self) -> &[u8] {
        match self {
            Llsd::Binary(bytes) => bytes,
            Llsd::String(s) => s.as_bytes(),
            _ => &[],
        }
    }

    /// Interpret an LLSD array of 3 reals as a vector. Each component is
    /// [`Llsd::as_f32`] of that item; a missing item is 0.
    pub fn as_vec3(&self) -> [f32; 3] {
        [
            self.at(0).as_f32(),
            self.at(1).as_f32(),
            self.at(2).as_f32(),
        ]
    }

    /// The four-component form of [`Llsd::as_vec3`].
    pub fn as_vec4(&self) -> [f32; 4] {
        [
            self.at(0).as_f32(),
            self.at(1).as_f32(),
            self.at(2).as_f32(),
            self.at(3).as_f32(),
        ]
    }
}

impl std::ops::Index<&str> for Llsd {
    type Output = Llsd;

    fn index(&self, key: &str) -> &Llsd {
        self.get(key)
    }
}

impl std::ops::Index<usize> for Llsd {
    type Output = Llsd;

    fn index(&self, idx: usize) -> &Llsd {
        self.at(idx)
    }
}

impl From<bool> for Llsd {
    fn from(v: bool) -> Self {
        Llsd::Boolean(v)
    }
}

impl From<i32> for Llsd {
    fn from(v: i32) -> Self {
        Llsd::Integer(v)
    }
}

/// The bits of a `u32`, as OpenMetaverse stores unsigned values in an
/// `OSDInteger`.
impl From<u32> for Llsd {
    fn from(v: u32) -> Self {
        Llsd::Integer(v as i32)
    }
}

impl From<f64> for Llsd {
    fn from(v: f64) -> Self {
        Llsd::Real(v)
    }
}

impl From<f32> for Llsd {
    fn from(v: f32) -> Self {
        Llsd::Real(f64::from(v))
    }
}

impl From<&str> for Llsd {
    fn from(v: &str) -> Self {
        Llsd::String(v.to_owned())
    }
}

impl From<String> for Llsd {
    fn from(v: String) -> Self {
        Llsd::String(v)
    }
}

impl From<Uuid> for Llsd {
    fn from(v: Uuid) -> Self {
        Llsd::Uuid(v)
    }
}

impl From<Vec<Llsd>> for Llsd {
    fn from(v: Vec<Llsd>) -> Self {
        Llsd::Array(v)
    }
}

impl From<Map> for Llsd {
    fn from(v: Map) -> Self {
        Llsd::Map(v)
    }
}

impl From<Vec<u8>> for Llsd {
    fn from(v: Vec<u8>) -> Self {
        Llsd::Binary(v)
    }
}

/// Build an LLSD map literal: `llsd_map! { "a" => 1, "b" => "x" }`.
#[macro_export]
macro_rules! llsd_map {
    ($($k:expr => $v:expr),* $(,)?) => {{
        #[allow(unused_mut)]
        let mut entries = $crate::Map::new();
        $(entries.insert(::std::string::String::from($k), $crate::Llsd::from($v));)*
        $crate::Llsd::Map(entries)
    }};
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookups_return_undef_when_absent() {
        let mut v = Llsd::Undef;
        v.insert("a", 1);
        v.insert("b", Llsd::Array(vec![Llsd::from("x")]));
        assert!(v.is_map());
        assert!(v.has("a") && !v.has("z"));
        assert_eq!(v["a"], Llsd::Integer(1));
        assert_eq!(v["b"][0], Llsd::String("x".into()));
        assert!(v["z"].is_undef() && v["b"][9].is_undef() && v[0].is_undef());
        assert_eq!(v.len(), 2);
        let mut n = Llsd::Integer(3);
        n.push(4);
        n.insert("k", 5);
        assert_eq!(n, Llsd::Integer(3));
        let mut a = Llsd::Undef;
        a.push(true);
        assert_eq!(a.as_array(), &[Llsd::Boolean(true)]);
        assert_eq!(llsd_map! { "a" => 1, "b" => "x" }.len(), 2);
    }

    #[test]
    fn numeric_accessors() {
        assert_eq!(Llsd::Real(2.5).as_i32(), 3);
        assert_eq!(Llsd::Real(-2.5).as_i32(), -3);
        assert_eq!(Llsd::Real(3e9).as_i32(), i32::MAX);
        assert_eq!(Llsd::Real(f64::NAN).as_i32(), 0);
        assert_eq!(Llsd::Real(2.5).as_u32(), 2);
        assert_eq!(Llsd::Real(-1.0).as_u32(), 0);
        assert_eq!(Llsd::Integer(-7).as_u32(), 4_294_967_289);
        assert_eq!(Llsd::Integer(-7).as_u64(), 4_294_967_289);
        assert_eq!(Llsd::String(" 42 ".into()).as_i32(), 42);
        assert_eq!(Llsd::String("12.7".into()).as_i32(), 12);
        assert_eq!(Llsd::String("4294967296".into()).as_i32(), 0);
        assert_eq!(Llsd::String("12.7".into()).as_u32(), 0);
        assert_eq!(Llsd::String("4294967297".into()).as_u32(), 1);
        assert_eq!(Llsd::String(" 4294967295 ".into()).as_u32(), u32::MAX);
        assert_eq!(Llsd::String("-1".into()).as_u32(), 0);
        assert_eq!(Llsd::String("18446744073709551616".into()).as_u32(), 0);
        assert_eq!(Llsd::String("4294967296".into()).as_u64(), 4_294_967_296);
        assert_eq!(Llsd::Binary(vec![1, 2, 3, 4, 5]).as_u32(), 0x0102_0304);
        assert_eq!(Llsd::Binary(vec![1, 2, 3, 4, 5]).as_u64(), 0x0102_0304);
        assert_eq!(
            Llsd::Binary((1..=9).collect()).as_u64(),
            0x0102_0304_0506_0708
        );
        assert_eq!(Llsd::Binary(vec![1, 2, 3]).as_i32(), 0);
        assert_eq!(Llsd::Date(-10_000_000).as_f64(), -1.0);
        assert_eq!(Llsd::Boolean(true).as_f32(), 1.0);
        assert_eq!(Llsd::from(u32::MAX), Llsd::Integer(-1));
    }

    #[test]
    fn truth_and_text() {
        for (v, want) in [
            (Llsd::Real(f64::NAN), true),
            (Llsd::Real(-0.0), false),
            (Llsd::String("FALSE".into()), false),
            (Llsd::String("0".into()), false),
            (Llsd::String("t".into()), true),
            (Llsd::Uuid(Uuid::from_u128(1)), false),
            (Llsd::new_array(), false),
        ] {
            assert_eq!(v.as_bool(), want, "{v:?}");
        }
        assert_eq!(Llsd::Boolean(false).to_string_value(), "");
        assert_eq!(Llsd::Boolean(true).to_osd_string(), "1");
        assert_eq!(Llsd::Real(1e20).to_string_value(), "100000000000000000000");
        assert_eq!(Llsd::Real(1e20).to_osd_string(), "1e+20");
        assert_eq!(Llsd::Binary(vec![1, 2, 3]).to_osd_string(), "AQID");
        assert_eq!(Llsd::Date(0).to_string_value(), "1970-01-01T00:00:00Z");
        assert_eq!(Llsd::Uri("u".into()).as_str(), "u");
        assert_eq!(Llsd::String("ab".into()).as_binary(), b"ab");
        assert_eq!(
            Llsd::String(" {97f4aeca-88a1-42a1-b385-b97b18abb255} ".into())
                .as_uuid()
                .to_string(),
            "97f4aeca-88a1-42a1-b385-b97b18abb255"
        );
        let id = Uuid::from_u128(0x97f4_aeca_88a1_42a1_b385_b97b_18ab_b255);
        assert_eq!(Llsd::Binary(id.as_bytes().to_vec()).as_uuid(), id);
        assert_eq!(Llsd::Binary(vec![1; 15]).as_uuid(), Uuid::nil());
        assert_eq!(Llsd::Binary(vec![1; 17]).as_uuid(), Uuid::nil());
        let v = Llsd::Array(vec![Llsd::Integer(1), Llsd::String("2.5".into())]);
        assert_eq!(v.as_vec3(), [1.0, 2.5, 0.0]);
        assert_eq!(v.as_vec4(), [1.0, 2.5, 0.0, 0.0]);
    }

    #[test]
    fn the_budget_grows_with_the_input_up_to_the_cap() {
        let mut small = Budget::for_input(10);
        assert!(small.charge(MIN_ALLOWANCE).is_ok());
        assert!(matches!(small.charge(1), Err(LlsdError::TooLarge)));
        let mut big = Budget::for_input(usize::MAX / 2);
        assert!(big.charge(MAX_PARSED_BYTES).is_ok());
        assert!(big.charge(1).is_err());
        let mut local = Budget::for_local_input(MAX_PARSED_BYTES);
        assert!(local.charge(MAX_PARSED_BYTES * 2).is_ok());
        assert!(local.charge_values(usize::MAX).is_err());
    }
}

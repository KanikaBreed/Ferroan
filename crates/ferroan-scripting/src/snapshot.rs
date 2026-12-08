// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The globals a YEngine snapshot holds, encoded for the shim.
//!
//! [`snapshot_globals`] walks the slot map the compiler recorded and takes one
//! value per global from the decoded [`MigrateArrays`]. The slua LSL compiler
//! names a compiled global `_g<name>` (`Compiler/src/LSLCompiler.cpp`
//! 2082-2084), so every entry carries that full name. The shim writes each
//! value into that global after the staged main initialized the globals and
//! before `state_entry` runs.
//!
//! The encoding is little-endian and every length is a fixed-width field the
//! shim bounds while it parses:
//!
//! ```text
//! blob  := u32 entry-count
//! entry := u16 name-len | name bytes | u8 kind | payload
//! kind 0 null:      no payload
//! kind 1 int:       i32
//! kind 2 float:     u32, the f32 bits
//! kind 3 string:    u32 len | bytes
//! kind 4 vector:    u32 x | u32 y | u32 z, the f32 bits
//! kind 5 rotation:  u32 x | u32 y | u32 z | u32 s, the f32 bits
//! kind 6 list:      u32 count | count encoded values
//! value := u8 kind | payload, the same rules inside a list
//! ```
//!
//! A float, a vector component or a rotation component is narrowed to f32
//! before it is written. The compiled code narrows a float global the same way
//! when the script assigns one (`LOP_LSL_DOUBLE2FLOAT`, `LSLCompiler.cpp`
//! 1268-1277), and LSL vectors and rotations are float32. A key global is a
//! plain string in the blob: YEngine stores both `string` and `key` globals in
//! `string[] iarStrings` (`XMRInstAbstract.cs` 52), so the slot map cannot
//! tell them apart and neither does this encoder. The shim keeps the declared
//! type on the way in: the staged main initializes every declared `key` global
//! as a `UTAG_UUID` userdata, and a string value loaded into such a global is
//! pushed as a key userdata (`executor.cpp` `write_globals`), so the compiled
//! code's `lsl.is_key_truthy` and the interned key equality keep working
//! after the load.

use ferroan_diag::{Kind, SCRIPT_SNAPSHOT_BYTES, refuse};

use crate::codec::{MigrateArrays, Value};
use crate::error::Failure;
use crate::object::Global;
use crate::slots::GlobalArray;

/// Bytes one encoded globals blob may hold.
///
/// The blob re-encodes one decoded migration stream, and that stream is
/// capped at [`yengine.migrate-bytes`](crate::MigrateArrays). This encoding
/// inlines a shared reference the stream counts once, so it is not provably
/// no larger; [`append`] refuses the append that would carry the blob past
/// this bound while the blob is written, and the same count is the shim's
/// parse cap.
pub const SNAPSHOT_BYTES: u64 = 8 * 1024 * 1024;

/// The prefix `slua` gives a compiled LSL global (`LSLCompiler.cpp` 2082-2084).
const GLOBAL_PREFIX: &[u8] = b"_g";

/// Nesting the encoder walks. The codec refuses a deeper list or array while
/// it reads (`yengine.migrate-depth`), so a decoded graph cannot be deeper;
/// this stops a later caller from handing over a deeper one.
const MAX_DEPTH: u32 = 64;

const KIND_NULL: u8 = 0;
const KIND_INT: u8 = 1;
const KIND_FLOAT: u8 = 2;
const KIND_STRING: u8 = 3;
const KIND_VECTOR: u8 = 4;
const KIND_ROTATION: u8 = 5;
const KIND_LIST: u8 = 6;

/// Encode the values a snapshot holds for the named globals in `globals`.
///
/// `globals` is the slot map the compiler recorded, in its order. Each global
/// must have a value in `arrays` at its own slot, and its type must be one of
/// the six arrays an ordinary LSL global takes. The result is the blob
/// [`crate::ScriptThread::run_snapshot_script`] passes to the shim.
///
/// # Errors
///
/// Returns [`Failure::Limit`] when an append would carry the encoded blob
/// past [`SNAPSHOT_BYTES`], and [`Failure::Object`] when a global has no
/// value, an unencodable type or a name too long for the encoding.
pub fn snapshot_globals(arrays: &MigrateArrays, globals: &[Global]) -> Result<Vec<u8>, Failure> {
    let count = u32::try_from(globals.len())
        .map_err(|_| Failure::Object("snapshot global count".into()))?;
    let mut out = Vec::new();
    append(&mut out, &count.to_le_bytes())?;
    for global in globals {
        let array = match GlobalArray::from_type_name(&global.type_name) {
            Some(array)
                if matches!(
                    array,
                    GlobalArray::Integers
                        | GlobalArray::Floats
                        | GlobalArray::Strings
                        | GlobalArray::Vectors
                        | GlobalArray::Rotations
                        | GlobalArray::Lists
                ) =>
            {
                array
            }
            _ => return Err(Failure::Object(format!("global type {}", global.type_name))),
        };
        let index = usize::try_from(global.index)
            .map_err(|_| Failure::Object("global index".to_string()))?;
        let value = arrays
            .get(array, index)
            .ok_or_else(|| Failure::Object(format!("global {} has no value", global.name)))?;
        // The name goes in as two appends, the prefix and the name itself,
        // so no intermediate buffer is built ahead of the bound.
        let name_len = u16::try_from(GLOBAL_PREFIX.len() + global.name.len())
            .map_err(|_| Failure::Object("global name".to_string()))?;
        append(&mut out, &name_len.to_le_bytes())?;
        append(&mut out, GLOBAL_PREFIX)?;
        append(&mut out, global.name.as_bytes())?;
        write_value(&mut out, value, 0)?;
    }
    Ok(out)
}

fn write_value(out: &mut Vec<u8>, value: Value<'_>, depth: u32) -> Result<(), Failure> {
    if depth > MAX_DEPTH {
        return Err(Failure::Object("snapshot depth".to_string()));
    }
    match value {
        Value::Null => append(out, &[KIND_NULL])?,
        Value::I32(int) | Value::LslInt(int) => {
            append(out, &[KIND_INT])?;
            append(out, &int.to_le_bytes())?;
        }
        Value::F64(bits) | Value::LslFloat(bits) => {
            append(out, &[KIND_FLOAT])?;
            append(out, &(f64::from_bits(bits) as f32).to_bits().to_le_bytes())?;
        }
        Value::F32(bits) => {
            append(out, &[KIND_FLOAT])?;
            append(out, &bits.to_le_bytes())?;
        }
        Value::Str(text) | Value::LslStr(Some(text)) => {
            append(out, &[KIND_STRING])?;
            let len =
                u32::try_from(text.len()).map_err(|_| Failure::Object("snapshot string".into()))?;
            append(out, &len.to_le_bytes())?;
            append(out, text.as_bytes())?;
        }
        Value::LslStr(None) => {
            return Err(Failure::Object("null LSL string".to_string()));
        }
        Value::Vector { x, y, z } => {
            append(out, &[KIND_VECTOR])?;
            for bits in [x, y, z] {
                append(out, &(f64::from_bits(bits) as f32).to_bits().to_le_bytes())?;
            }
        }
        Value::Rotation { x, y, z, s } => {
            append(out, &[KIND_ROTATION])?;
            for bits in [x, y, z, s] {
                append(out, &(f64::from_bits(bits) as f32).to_bits().to_le_bytes())?;
            }
        }
        Value::List(values) => {
            append(out, &[KIND_LIST])?;
            let count =
                u32::try_from(values.len()).map_err(|_| Failure::Object("snapshot list".into()))?;
            append(out, &count.to_le_bytes())?;
            for index in 0..values.len() {
                let item = values
                    .get(index)
                    .ok_or_else(|| Failure::Object("snapshot list item".to_string()))?;
                write_value(out, item, depth + 1)?;
            }
        }
        Value::Bool(_) | Value::Char(_) | Value::Array { .. } => {
            return Err(Failure::Object("snapshot value type".to_string()));
        }
    }
    Ok(())
}

/// Append `bytes` to the blob being encoded, refusing the append that would
/// carry it past [`SNAPSHOT_BYTES`].
///
/// The bound runs while the blob is written, not after: the encoding inlines
/// a shared reference the migration stream counts once, so the encoded length
/// is not bounded by the stream length. Refusing before the append keeps a
/// decoded graph whose references share a subtree from growing the blob past
/// the bound however deep those references nest, and no append allocates
/// past it.
///
/// # Errors
///
/// Returns [`Failure::Limit`] with [`SCRIPT_SNAPSHOT_BYTES`] when the append
/// would carry the blob past the bound, reporting the length it would have.
fn append(out: &mut Vec<u8>, bytes: &[u8]) -> Result<(), Failure> {
    let len = u64::try_from(out.len()).unwrap_or(u64::MAX);
    let add = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    let would = len.saturating_add(add);
    if would > SNAPSHOT_BYTES {
        refuse(
            SCRIPT_SNAPSHOT_BYTES,
            Kind::Hard,
            SNAPSHOT_BYTES,
            would,
            "script.snapshot",
        );
        return Err(Failure::Limit {
            id: SCRIPT_SNAPSHOT_BYTES,
        });
    }
    out.extend_from_slice(bytes);
    Ok(())
}

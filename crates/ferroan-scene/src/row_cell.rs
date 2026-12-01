// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! One SQL cell from SQLite, MySQL or PostgreSQL.
//!
//! An integer is tried before a real, which is what the SQLite settings
//! reader already does. A missing name is [`Cell::Missing`]. Null is
//! [`Cell::Null`]. A value none of these types can decode is an error.

use sqlx::Row;
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Cell {
    Missing,
    Null,
    Int(i64),
    Float(f64),
    Bool(bool),
    Text(String),
    Bytes(Vec<u8>),
}

pub(crate) trait CellRow: Row {
    fn read_cell(&self, name: &str) -> Result<Cell, String>;
}

// The first successful decode wins. ColumnNotFound stops the search:
// the name is absent on every type. PostgreSQL has no u32 or u64, so the
// two backends do not share one bound.
macro_rules! decode_column {
    ($row:expr, $name:expr, $($ty:ty => $map:expr),+ $(,)?) => {{
        let row = $row;
        let name = $name;
        $(
            match row.try_get::<Option<$ty>, &str>(name) {
                Ok(Some(decoded)) => return Ok($map(decoded)),
                Ok(None) => return Ok(Cell::Null),
                Err(sqlx::Error::ColumnNotFound(_)) => return Ok(Cell::Missing),
                Err(_) => {}
            }
        )+
        Err(format!("column {name} could not be read"))
    }};
}

impl CellRow for sqlx::mysql::MySqlRow {
    fn read_cell(&self, name: &str) -> Result<Cell, String> {
        decode_column!(
            self,
            name,
            i64 => Cell::Int,
            i32 => |value| Cell::Int(i64::from(value)),
            i16 => |value| Cell::Int(i64::from(value)),
            i8 => |value| Cell::Int(i64::from(value)),
            u32 => |value| Cell::Int(i64::from(value)),
            u64 => |value| match i64::try_from(value) {
                Ok(narrow) => Cell::Int(narrow),
                Err(_) => Cell::Float(widen_u64(value)),
            },
            f64 => Cell::Float,
            f32 => |value| Cell::Float(f64::from(value)),
            bool => Cell::Bool,
            String => Cell::Text,
            Uuid => |value: Uuid| Cell::Text(value.as_hyphenated().to_string()),
            Vec<u8> => Cell::Bytes,
        )
    }
}

impl CellRow for sqlx::postgres::PgRow {
    fn read_cell(&self, name: &str) -> Result<Cell, String> {
        decode_column!(
            self,
            name,
            i64 => Cell::Int,
            i32 => |value| Cell::Int(i64::from(value)),
            i16 => |value| Cell::Int(i64::from(value)),
            i8 => |value| Cell::Int(i64::from(value)),
            f64 => Cell::Float,
            f32 => |value| Cell::Float(f64::from(value)),
            bool => Cell::Bool,
            String => Cell::Text,
            Uuid => |value: Uuid| Cell::Text(value.as_hyphenated().to_string()),
            Vec<u8> => Cell::Bytes,
        )
    }
}

/// An unsigned value past `i64` stays visible as a real. Decimal parsing
/// rounds the same way a cast to `f64` would, without a precision-loss lint.
fn widen_u64(value: u64) -> f64 {
    value.to_string().parse::<f64>().unwrap_or(f64::MAX)
}

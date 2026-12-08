// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Bounds that do not come from the database or the connection string.

use std::time::Duration;

/// Maximum connections in one pool. Tranquillity's `Maximum Pool Size` is not honoured.
pub const MAX_POOL_CONNECTIONS: u32 = 8;

/// How long [`crate::close_sqlx_pool`] keeps closing again after sqlx's close
/// has returned with a connection still counted, before it warns and
/// returns. The return and close tasks finish in milliseconds. A connection a
/// caller still holds is not covered: sqlx's close itself waits for it.
pub const CLOSE_WAIT: Duration = Duration::from_secs(5);

/// Passes of [`crate::close_sqlx_pool`] that only yield to the runtime before
/// it starts waiting [`CLOSE_STEP`] between passes.
pub const CLOSE_YIELDS: u32 = 64;

/// How long one later pass of [`crate::close_sqlx_pool`] waits, on the
/// blocking pool, so a stuck return task does not keep a core busy.
pub const CLOSE_STEP: Duration = Duration::from_millis(1);

/// Bytes in one PostgreSQL zone value (`db.timezone`).
///
/// `Timezone=` and `PGTZ` are sent as given. A stored role, database, command-line
/// or file value is taken as stored. An empty value is not a zone. A longer value
/// is refused before `set_config`.
pub const TIMEZONE_BYTES: usize = 128;

/// How long [`crate::Pool::open`] waits for a connection from the pool.
pub const ACQUIRE_TIMEOUT: Duration = Duration::from_secs(10);

/// Row Tranquillity inserts when it creates the `migrations` table.
pub const MIGRATIONS_STORE: &str = "migrations";

/// Version of that meta row. Tranquillity does not migrate it past 1.
pub const MIGRATIONS_VERSION: i32 = 1;

/// A service opens at most this many stores on one connection.
pub const MAX_STORES_PER_OPEN: usize = 32;

// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

use thiserror::Error;

#[derive(Debug, Error)]
pub enum TerrainError {
    #[error("terrain edge is outside 16..=4096 or is not a multiple of 16")]
    Edge,
    #[error("terrain blob exceeds the byte cap")]
    Blob,
    #[error("terrain revision {0} is not Variable2D (22) or Variable2DGzip (23)")]
    Revision(i32),
    #[error("terrain blob is truncated or not gzip")]
    Damaged,
    #[error("terrain store: {0}")]
    Store(String),
    #[error("terrain frame stopped")]
    Stopped,
    #[error("terrain frame thread did not start")]
    Thread,
    #[error("terrain frame has no heightmap")]
    NoMap,
    #[error("scene inbound queue is full")]
    InboundFull,
    #[error("an object say is already in flight")]
    SayInFlight,
    #[error("RAW32 terrain could not be decoded")]
    Raw32,
    /// The region ini's OSSL gate could not be read: `AllowOSFunctions` or
    /// `PermissionErrorToOwner` is neither `true` nor `false`. The pin's
    /// `PhloxEngine.Initialise` throws there, and the region does not start.
    #[error("OSSL configuration: {0}")]
    Ossl(#[from] ferroan_scripting::OsslConfigError),
}

#[derive(Debug, Error)]
pub enum ObjectError {
    #[error("region store: {0}")]
    Store(String),
    #[error("region prim count {observed} exceeds {configured}")]
    Objects { configured: u64, observed: u64 },
    #[error("unreadable prim row count {observed} exceeds {configured}")]
    Unreadable { configured: u64, observed: u64 },
    #[error("linkset prim count {observed} exceeds {configured}")]
    Linkset { configured: u64, observed: u64 },
    #[error("task inventory count {observed} exceeds {configured}")]
    TaskItems { configured: u64, observed: u64 },
}

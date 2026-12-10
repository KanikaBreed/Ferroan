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
//   Source/OpenSim.Server.Handlers/Grid/GridServerPostHandler.cs
//   Source/OpenSim.Services.GridService/GridService.cs
//   Source/OpenSim.Services.Interfaces/IGridService.cs (GridRegion)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a (Pin10)
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The grid service: registration, deregistration, the id lookups and
//! `POST /grid`, over the regions store.
//!
//! `GridService` follows `GridService.cs` for the six operations the row
//! names; the store underneath is Q29a's [`crate::regions`]. `GridRegion`
//! keeps the dictionary constructor's failure shapes and the `sizeY`
//! else-branch bug (TB285) as the pin's wire answers them. The handler
//! answers the two reply documents and every method as 200
//! `application/xml`. The name lookups, the region lists, the flags, the
//! extra features and the console commands are later parts of P1.6.

mod http;
mod open;
mod service;
mod wire;

pub use http::{GridHttp, dispatch};
pub use open::{DEFAULT_REALM, GridError};
pub use service::{
    GridClock, GridService, GridSettings, MAXIMUM_REGION_SIZE, RegisterOutcome, SystemClock,
};
pub use wire::{
    GridRegion, GridRegionError, escape_for_like, failure_xml, neighbours_document, region_document,
};

#[cfg(test)]
mod tests;

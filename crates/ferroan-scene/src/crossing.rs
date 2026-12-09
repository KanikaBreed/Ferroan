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
//   Source/OpenSim.Region.Framework/Scenes/SceneObjectGroup.cs
//     (AbsolutePosition, StartCrossing, CrossAsyncCore, CrossAsyncCompleted)
//   Source/OpenSim.Region.CoreModules/Framework/EntityTransfer/EntityTransferModule.cs
//     (CrossPrimGroupIntoNewRegion)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! Riderless object crossings out of this region (P2.10b).
//!
//! A root position outside the region starts a crossing: the frame marks the
//! group in transit, snapshots it, and hands a [`CrossJob`] to the region's
//! crossing worker. The worker finds the destination, posts `CreateObject`
//! and reports back with `TerrainFrame::finish_crossing`. Only a successful
//! create deletes the source, silently and from the store. A refusal, a
//! failed post or no region beyond keeps the group, put back inside the
//! border with a full update to every viewer. No held crossing is offered
//! (D39), and no rider crosses.

use tokio::sync::mpsc::Receiver;
use uuid::Uuid;

use crate::ObjectGroup;

/// Crossings in transit at once (`region.cross-jobs`). C# starts one thread
/// per crossing with no cap (`Util.FireAndForget` in `StartCrossing`). A
/// crossing past this bound is refused before the group is marked in transit,
/// so it stays where it was and the viewer's terse update snaps it back.
pub const CROSS_JOBS: usize = 16;

/// One crossing for the region's worker.
#[derive(Clone, Debug)]
pub struct CrossJob {
    /// The root's local id, which `finish_crossing` names.
    pub root: u32,
    /// The root part's uuid, the object path's id.
    pub root_id: Uuid,
    /// The refused position, in this region's coordinates.
    pub target: [f32; 3],
    /// The group as it was when the crossing started.
    pub group: ObjectGroup,
    /// `HasGroupChanged`, sent as `modified`.
    pub modified: bool,
}

/// The receiving end the region's crossing worker takes once.
pub struct CrossInbox {
    rx: Receiver<CrossJob>,
}

impl CrossInbox {
    pub(crate) fn new(rx: Receiver<CrossJob>) -> Self {
        Self { rx }
    }

    /// The next job, or `None` once the frame has stopped.
    pub async fn recv(&mut self) -> Option<CrossJob> {
        self.rx.recv().await
    }

    /// A job already queued. Tests poll with this.
    #[cfg(test)]
    pub(crate) fn try_recv(&mut self) -> Option<CrossJob> {
        self.rx.try_recv().ok()
    }
}

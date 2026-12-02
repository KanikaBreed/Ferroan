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
//   Source/OpenSim.Region.Framework/Scenes/ScenePresence.cs
//     (CompleteMovement's SendInitialAvatarDataToAllAgents, appearance and
//      animation loop, SendOtherAgentsAvatarFullToMe, SendAnimPack,
//      HasMovedAway, MakeChildAgent's kills, SendKillTo)
//   Source/OpenSim.Region.Framework/Scenes/Scene.cs (RemoveClient's kill)
//   Source/OpenSim.Region.ClientStack.LindenUDP/LLClientView.cs
//     (SendEntityFullUpdateImmediate, CreateAvatarUpdateBlock's live values,
//      SendKillObject)
//   KanikaBreed/OpenSim-Tranquillity @ c401bceecd1684832ae8ba86a31b5ee01a4ded7b
// Camera constraints also follow ScenePresence.cs 2688–2738 at Pin9
// 41f18f983bb2bfc82e033fed410d361ba57d5aa4.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! What one viewer is told about the other avatars, outside the entity
//! queue. C# writes these straight onto the viewer's task category:
//! `SendEntityFullUpdateImmediate`, `SendAppearance`, `SendAnimations` and
//! `SendKillObject`.
//! The frame decides when and to whom; the circuit writes the packets in
//! the order they were queued.
//!
//! - An arrival (`CompleteMovement`) sends the avatar's full update to every
//!   other attached viewer, then its appearance to each of them. Its own
//!   viewer gets both from its circuit. Its animations follow, on its own
//!   viewer and on each of the others (`SendAnimPackToAgent`,
//!   `SendAnimPackToAgentNF`).
//! - `SendInitialData` sends every other root avatar's full update,
//!   appearance and animations to the viewer that has just finished its wait.
//! - A root's animation pack (`SendAnimPack`) goes to every viewer, its own
//!   and children included, whenever its animator owes one.
//! - A root that leaves the region (`RemoveClient`) is killed on every other
//!   viewer. A hop away kills it on every root viewer that has no child in
//!   the destination (`MakeChildAgent`), and a hop out of view range kills
//!   it, and every other root on it, both ways first (`HasMovedAway(false)`).
//!
//! - Every 50th frame each viewer whose circuit is open gets the minimap
//!   dots ([`crate::coarse`]), behind whatever is already waiting.
//!
//! Attachments are a later row (P2.4). Nothing hides an avatar by parcel
//! yet (`ParcelHideThisAvatar`).

use std::collections::VecDeque;
use std::sync::Arc;

use ferroan_diag::{Kind, REGION_AVATAR_PACKETS, refuse};
use uuid::Uuid;

use crate::animation::Anim;
use crate::coarse::CoarseLocations;

/// Waiting avatar packets per viewer. C# writes them to the outbox with no
/// bound; Ferroan refuses the next one past this (`region.avatar-packets`).
/// The circuit takes them only while its reliable window has room, so a
/// viewer that stops acknowledging leaves them here.
pub const MAX_AVATAR_PACKETS: usize = 4096;

/// What `CreateAvatarUpdateBlock` and `SendAppearance` read that the frame
/// does not own: the name, the group title and the stored appearance.
#[derive(Clone, Debug, PartialEq)]
pub struct AvatarLook {
    pub first_name: String,
    pub last_name: String,
    /// `ScenePresence.Grouptitle`. Empty when no groups module set a title.
    pub title: String,
    pub visual_params: Vec<u8>,
    /// `TextureEntry.GetBakesBytes`.
    pub texture: Vec<u8>,
    /// `AvatarAppearance.AvatarHeight`, the Z of `AvatarSize`.
    pub height: f32,
    /// `AvatarPreferencesHoverZ`.
    pub hover: f32,
}

/// One avatar as `CreateAvatarUpdateBlock` reads it when the packet is
/// built: the live presence values at that moment.
#[derive(Clone, Debug, PartialEq)]
pub struct AvatarFull {
    pub agent: Uuid,
    pub local_id: u32,
    pub look: Arc<AvatarLook>,
    pub collision_plane: [f32; 4],
    /// `OffsetPosition`: the region position of an avatar that does not sit.
    pub position: [f32; 3],
    pub velocity: [f32; 3],
    /// `Rotation`, with X and Y already zeroed when the avatar neither flies
    /// nor sits on an object.
    pub rotation: [f32; 4],
}

/// One packet for one viewer, in queue order.
#[derive(Clone, Debug, PartialEq)]
pub enum AvatarPacket {
    /// `SendEntityFullUpdateImmediate` of an avatar.
    Full(AvatarFull),
    /// `SendAppearanceToAgentNF` with cofVersion -1.
    Appearance { agent: Uuid, look: Arc<AvatarLook> },
    /// `SendAnimations`: `agent`'s set as `GetArrays` reads it when queued,
    /// the default first. The circuit builds the blocks for its viewer.
    Animations { agent: Uuid, animations: Vec<Anim> },
    /// `SendKillObject`.
    Kill(Vec<u32>),
    /// The controlling viewer’s camera collision plane.
    CameraConstraint([f32; 4]),
    /// `SendCoarseLocationUpdate`.
    Coarse(CoarseLocations),
    /// `SendAlertMessage`. The text is the dialog body.
    Alert(String),
}

// Normalization follows OpenMetaverse.Types/Vector3.cs at a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b.
/*
 * Copyright (c) 2006-2016, openmetaverse.co
 * All rights reserved.
 *
 * - Redistribution and use in source and binary forms, with or without
 *   modification, are permitted provided that the following conditions are met:
 *
 * - Redistributions of source code must retain the above copyright notice, this
 *   list of conditions and the following disclaimer.
 * - Neither the name of the openmetaverse.co nor the names
 *   of its contributors may be used to endorse or promote products derived from
 *   this software without specific prior written permission.
 *
 * THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
 * AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
 * IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
 * ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE
 * LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
 * CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
 * SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
 * INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
 * CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
 * ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
 * POSSIBILITY OF SUCH DAMAGE.
 */
/// Per-viewer state of ScenePresence.RayCastCameraCallback.
pub(crate) struct CameraConstraint {
    active: bool,
    last: [f32; 4],
}

impl Default for CameraConstraint {
    fn default() -> Self {
        Self {
            active: false,
            last: [0.0, 0.0, 0.0, 1.0],
        }
    }
}

impl CameraConstraint {
    pub(crate) fn callback(
        &mut self,
        ray: ferroan_physics::CameraReply,
        viewer: u32,
        solid: bool,
    ) -> Option<[f32; 4]> {
        let plane = if ray.hit && ray.id != viewer {
            if ray.id != 0 && !solid {
                return None;
            }
            let point = ray.position_bits.map(f32::from_bits);
            let normal = ray.normal_bits.map(f32::from_bits);
            if !point.into_iter().chain(normal).all(f32::is_finite) {
                return None;
            }
            let round =
                |x: f32, scale: f64| ((f64::from(x) * scale).round_ties_even() / scale) as f32;
            let point = point.map(|x| round(x, 10.0));
            let normal = normal.map(|x| round(x, 100.0));
            let squared = normal[0] * normal[0] + normal[1] * normal[1] + normal[2] * normal[2];
            let n = camera_normal(normal, squared);
            self.active = true;
            [
                n[0],
                n[1],
                n[2],
                point[0] * n[0] + point[1] * n[1] + point[2] * n[2],
            ]
        } else if self.active {
            self.active = false;
            [0.9, 0.0, 0.361, -9000.0]
        } else {
            return None;
        };
        if plane == self.last {
            return None;
        }
        self.last = plane;
        Some(plane)
    }
}

fn camera_normal(normal: [f32; 3], squared: f32) -> [f32; 3] {
    if squared <= 1e-6 {
        return [0.0; 3];
    }
    let length = squared.sqrt();
    // Vector3.Normalize uses DIVPS when .NET's Sse41.IsSupported.
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    if std::is_x86_feature_detected!("sse4.1") {
        return normal.map(|x| x / length);
    }
    let reciprocal = 1.0 / length;
    normal.map(|x| x * reciprocal)
}

/// The packets waiting for one viewer's circuit.
#[derive(Debug, Default)]
pub(crate) struct AvatarPackets {
    waiting: VecDeque<AvatarPacket>,
}

impl AvatarPackets {
    /// Queue one packet. Past [`MAX_AVATAR_PACKETS`] the packet is refused.
    /// A minimap update replaces one still waiting at the back: the circuit
    /// has not taken the older list, and the viewer keeps only the newest.
    pub(crate) fn push(&mut self, packet: AvatarPacket) -> bool {
        if let AvatarPacket::Coarse(_) = &packet
            && let Some(last @ AvatarPacket::Coarse(_)) = self.waiting.back_mut()
        {
            *last = packet;
            return true;
        }
        if self.waiting.len() >= MAX_AVATAR_PACKETS {
            refuse(
                REGION_AVATAR_PACKETS,
                Kind::Hard,
                MAX_AVATAR_PACKETS as u64,
                self.waiting.len() as u64 + 1,
                "avatar-packets",
            );
            return false;
        }
        self.waiting.push_back(packet);
        true
    }

    /// The oldest `max` packets, in order.
    pub(crate) fn take(&mut self, max: usize) -> Vec<AvatarPacket> {
        let count = max.min(self.waiting.len());
        self.waiting.drain(..count).collect()
    }

    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.waiting.is_empty()
    }
}

/// The rotation `CreateAvatarUpdateBlock` writes: X and Y are zeroed when the
/// avatar neither flies nor sits on an object.
pub(crate) fn block_rotation(rotation: [f32; 4], full: bool) -> [f32; 4] {
    if full {
        rotation
    } else {
        [0.0, 0.0, rotation[2], rotation[3]]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_standing_block_keeps_only_the_yaw() {
        let tilted = [0.1, 0.2, 0.3, 0.9];
        assert_eq!(block_rotation(tilted, false), [0.0, 0.0, 0.3, 0.9]);
        assert_eq!(block_rotation(tilted, true), tilted);
    }

    #[test]
    fn packets_past_the_bound_are_refused_and_the_rest_keep_their_order() {
        let mut packets = AvatarPackets::default();
        for id in 0..MAX_AVATAR_PACKETS as u32 {
            assert!(packets.push(AvatarPacket::Kill(vec![id])));
        }
        assert!(!packets.push(AvatarPacket::Kill(vec![u32::MAX])));
        let first = packets.take(1);
        assert_eq!(first, [AvatarPacket::Kill(vec![0])]);
        let taken = packets.take(usize::MAX);
        assert_eq!(taken.len(), MAX_AVATAR_PACKETS - 1);
        assert_eq!(taken[0], AvatarPacket::Kill(vec![1]));
        assert_eq!(
            taken[MAX_AVATAR_PACKETS - 2],
            AvatarPacket::Kill(vec![MAX_AVATAR_PACKETS as u32 - 1])
        );
        assert!(packets.is_empty());
    }

    fn coarse(you: i16) -> AvatarPacket {
        AvatarPacket::Coarse(CoarseLocations {
            locations: Vec::new(),
            you,
            prey: -1,
            agents: Vec::new(),
        })
    }

    #[test]
    fn a_waiting_minimap_update_is_replaced_only_at_the_back() {
        let mut packets = AvatarPackets::default();
        assert!(packets.push(coarse(0)));
        assert!(packets.push(coarse(1)));
        assert!(packets.push(AvatarPacket::Kill(vec![7])));
        assert!(packets.push(coarse(2)));
        assert_eq!(
            packets.take(usize::MAX),
            [coarse(1), AvatarPacket::Kill(vec![7]), coarse(2)]
        );
    }
}

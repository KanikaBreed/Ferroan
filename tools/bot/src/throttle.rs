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
// Written for Ferroan from the C# sources
//   OpenMetaverse/AgentThrottle.cs (the seven channels and ToBytes: little-
//     endian floats in bits per second)
//   OpenSim-NGC/libopenmetaverse @ a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b
//   Source/OpenSim.Region.ClientStack.LindenUDP/LLUDPClient.cs
//     (SetThrottles reads the same seven floats)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// The rates are the bot's AgentThrottle as fixtures/throttle/rates.json
// (case `bot_6000`, produced by tools/throttle-oracle from that C#) records
// it. The rate values themselves come from Aurora Viewer's throttle; the
// maintainer's ruling in D162 covers that reference.
// This file is a clean rewrite for the MIT relicense (Q408) and contains no
// Aurora Viewer code.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The seven AgentThrottle channel rates.

/// Resend, Land, Wind, Cloud, Task, Texture, Asset.
pub const CHANNELS: usize = 7;

/// The bot's channel rates in kb/s (1024 bits), 6_000 kb/s in total, in
/// channel order. Task and Texture carry most of it, as object updates and
/// textures are what a viewer waits for after arrival.
const RATES_KBPS: [f32; CHANNELS] = [600.0, 400.0, 80.0, 80.0, 2_050.0, 2_050.0, 740.0];

/// Bits per second for the bot's one AgentThrottle.
///
/// The simulator reads the blob as seven little-endian `f32`s
/// (`LLUDPClient.SetThrottles`), the layout `AgentThrottle.ToBytes` writes.
pub fn initial_throttle_bits() -> [f32; CHANNELS] {
    RATES_KBPS.map(|kbps| kbps * 1024.0)
}

/// [`initial_throttle_bits`] as the 28-byte `Throttle.Throttles` field.
pub fn initial_throttle_bytes() -> Vec<u8> {
    initial_throttle_bits()
        .iter()
        .flat_map(|bits| bits.to_le_bytes())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `fixtures/throttle/rates.json`, case `bot_6000`: the blob C# was given.
    const CSHARP_BOT_BLOB: &str = "000016490000c8480000a0470000a0470020004a0020004a00003949";

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    #[test]
    fn the_blob_is_the_one_the_csharp_fixture_replays() {
        assert_eq!(hex(&initial_throttle_bytes()), CSHARP_BOT_BLOB);
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/throttle/rates.json"
        );
        let text = std::fs::read_to_string(path).unwrap();
        assert!(text.contains(&format!("\"blob\": \"{CSHARP_BOT_BLOB}\"")));
    }

    #[test]
    fn the_rates_total_six_thousand_kbps() {
        let total: f32 = initial_throttle_bits().iter().sum();
        assert_eq!(total, 6_000.0 * 1024.0);
        assert_eq!(initial_throttle_bytes().len(), CHANNELS * 4);
    }
}

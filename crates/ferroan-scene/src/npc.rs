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
//   Source/OpenSim.Region.OptionalModules/World/NPC/NPCModule.cs
//     (the cap field initial 48, `Initialise` 54–76, `AddRegion`'s enabled
//      gate 78–82, the cap test inside `CreateNPC` 162–166)
//   Source/OpenSim.Region.Framework/Interfaces/INPCModule.cs
//     (`NPCOptionsFlags` 35–43)
//   Source/OpenSim.Framework/PresenceType.cs (`PresenceType` 32–36)
//   Source/OpenSim.Region.OptionalModules/World/NPC/BotManager.cs
//     (`Initialise` 184–197, the same `[NPC]` test the bot module takes)
//   Source/OpenSim.Server.RegionServer/AppData/RegionServerDefaults.ini
//     (the shipped `[NPC]` section 2829–2850, every key commented)
//   KanikaBreed/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// `CreateNPC`'s owner, group title, appearance and attachments, its agent-id
// collision refusal and `DeleteNPC` are P5.41, the bot module's session is
// P5.45, and the NPC's move, sit, chat and permissions are P5.42 to P5.44;
// none of those is ported here. The presence's absence from the grid presence
// and grid-user reports is structural in Ferroan: a seated NPC gets no viewer
// circuit, so neither detector's `OnMakeRootAgent` path is reached
// (`PresenceDetector.cs` 64–87 and `ActivityDetector.cs` 67–93, each returning
// on `sp.IsNPC` before it reports).
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The region's NPC module: which `[NPC]` section enables it, the per-scene
//! creation cap, and the presence kind an NPC seats as (Q627).
//!
//! Tranquillity's [`NPCModule`] turns on only when a `[NPC]` section exists
//! and its `Enabled` key is true, and that key defaults to true
//! (`NPCModule.cs` 54–58). The shipped `RegionServerDefaults.ini` carries the
//! section with every key commented (2829–2850), so a stock region runs the
//! module with the Nini defaults: the four option flags true and the cap at
//! its field initial, 40 (48). A region with no `[NPC]` section runs neither
//! this module nor `BotManager`, which takes the same test
//! (`BotManager.cs` 184–189); the bot module itself is P5.45.
//!
//! The cap gate is `m_MaxNumberNPCperScene > 0` (162–166), so a configured 0
//! and a negative value are both unlimited, as the shipped ini comment says
//! (2833–2835). The count the gate compares is the pin's
//! `Scene.GetRootNPCCount`, which at this pin delegates to the root-*agent*
//! count (`Scene.cs` 5708–5711, TB308); [`NpcModule::cap_allows`] takes that
//! count from its caller, and the create that supplies it is P5.41.

use ferroan_diag::{Kind, NPC_CAP};

/// `NPCModule.cs` 48: the field initial, and the `GetInt` default at 74.
pub const DEFAULT_MAX_NPCS_PER_SCENE: i32 = 40;

/// The route [`NpcModule::cap_allows`] reports under. The pin's refusal is
/// `CreateNPC`'s `return UUID.Zero` (162–166).
const CAP_ROUTE: &str = "npc.create";

/// `PresenceType.cs` 32–36. `ScenePresence.PresenceType` sets `IsNPC` from it
/// (`ScenePresence.cs` 131–137); a Ferroan presence carries the kind beside
/// its pose, and the frame seats an NPC with no viewer circuit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PresenceType {
    /// A viewer login. The default: every presence the admission path seats.
    #[default]
    User,
    /// `PresenceType.Npc`. An NPC seats with no viewer circuit, no caps and no
    /// grid presence or grid-user report, and becomes a root presence when its
    /// create completes the movement: `CompleteMovement` calls `MakeRootAgent`,
    /// which swaps the root count carrying `IsNPC` and fires `OnMakeRootAgent`,
    /// the event both grid detectors answer by returning on `sp.IsNPC`
    /// (`ScenePresence.cs` 2375, 1435, 1650 and 1659). P5.41.
    Npc,
}

/// The resolved `[NPC]` section: [`NpcModuleConfig::default`] is the shipped
/// region, the master ini's section with every key commented, so the Nini
/// defaults apply. A region that names no `[NPC]` section is
/// [`NpcModuleConfig::disabled`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NpcModuleConfig {
    /// `config != null && config.GetBoolean("Enabled", true)` (58). False for
    /// a missing section and for `Enabled = false`; a value that is neither
    /// `true` nor `false` stops startup, as Nini's `GetBoolean` throwing
    /// `ArgumentException` out of `Initialise` does.
    pub enabled: bool,
    /// `AllowNotOwned` (62–63), default true. Read only while enabled, so a
    /// disabled module keeps every flag at `NPCOptionsFlags.None` (59).
    pub allow_not_owned: bool,
    /// `AllowSenseAsAvatar` (65–66), default true. Read only while enabled.
    pub allow_sense_as_avatar: bool,
    /// `AllowCloneOtherAvatars` (68–69), default true. Read only while
    /// enabled.
    pub allow_clone_other_avatars: bool,
    /// `NoNPCGroup` (71–72), default true. True means the module does not
    /// force the `- NPC -` title. Read only while enabled.
    pub no_npc_group: bool,
    /// `MaxNumberNPCsPerScene` (74), the field initial 40 (48) as the default.
    /// Read only while enabled, so a disabled module keeps 40 whatever the
    /// section sets. A value that is not a signed 32-bit integer stops
    /// startup, as `GetInt` throwing does; the pin throws `OverflowException`
    /// past the i32 range where Rust's parse fails, and both stop the region.
    pub max_npcs_per_scene: i32,
}

impl Default for NpcModuleConfig {
    /// The shipped region: the `[NPC]` section exists (2829–2850) with every
    /// key commented, so `GetBoolean` answers its default true for `Enabled`
    /// and the four flags, and `GetInt` answers 40 for the cap.
    fn default() -> Self {
        Self {
            enabled: true,
            allow_not_owned: true,
            allow_sense_as_avatar: true,
            allow_clone_other_avatars: true,
            no_npc_group: true,
            max_npcs_per_scene: DEFAULT_MAX_NPCS_PER_SCENE,
        }
    }
}

impl NpcModuleConfig {
    /// A missing `[NPC]` section, or one with `Enabled` false: `Initialise`
    /// sets `Enabled` false (58), leaves the flags at `None` (59) and never
    /// reaches the four flag reads or the cap read (60–75), so the cap field
    /// keeps its initial 40 (48) whatever the section sets.
    pub fn disabled() -> Self {
        Self {
            enabled: false,
            allow_not_owned: false,
            allow_sense_as_avatar: false,
            allow_clone_other_avatars: false,
            no_npc_group: false,
            max_npcs_per_scene: DEFAULT_MAX_NPCS_PER_SCENE,
        }
    }
}

/// The region's NPC module, installed from the resolved `[NPC]` section
/// before logins as the pin's `Initialise` runs before the first client
/// (`NPCModule.cs` 54). The default is the shipped region.
#[derive(Clone, Debug)]
pub struct NpcModule {
    config: NpcModuleConfig,
}

impl Default for NpcModule {
    fn default() -> Self {
        Self::new(NpcModuleConfig::default())
    }
}

impl NpcModule {
    pub fn new(config: NpcModuleConfig) -> Self {
        Self { config }
    }

    /// `Enabled` (52, 58). `AddRegion` registers `INPCModule` only while it is
    /// true (78–82), so a disabled module is never reached by a scene.
    pub fn enabled(&self) -> bool {
        self.config.enabled
    }

    /// The resolved section: the four option flags and the cap.
    pub fn config(&self) -> &NpcModuleConfig {
        &self.config
    }

    /// `m_MaxNumberNPCperScene` (48, 74).
    pub fn max_npcs_per_scene(&self) -> i32 {
        self.config.max_npcs_per_scene
    }

    /// The cap test of `CreateNPC` (162–166): the gate is
    /// `m_MaxNumberNPCperScene > 0`, so a configured 0 and a negative value
    /// are both unlimited, and past the gate a scene that already holds
    /// `current` root presences refuses one more at or above the cap. The pin
    /// compares `scene.GetRootNPCCount()`, which at this pin is the root-agent
    /// count (`Scene.cs` 5708–5711, TB308); the count is the caller's, and the
    /// create that reads it is P5.41. A refusal reports `region.npc-cap`.
    pub fn cap_allows(&self, current: usize) -> bool {
        let max = self.config.max_npcs_per_scene;
        // The gate is `> 0`, so `max` fits a `u64` here without a cast that
        // could wrap.
        if max > 0 && current as i64 >= i64::from(max) {
            ferroan_diag::refuse(NPC_CAP, Kind::Hard, max as u64, current as u64, CAP_ROUTE);
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The shipped region: the section exists with every key commented, so
    /// every read answers its default (`NPCModule.cs` 58–74).
    #[test]
    fn the_shipped_section_enables_the_module_at_the_default_cap() {
        let module = NpcModule::default();
        assert!(module.enabled());
        let config = module.config();
        assert!(config.allow_not_owned);
        assert!(config.allow_sense_as_avatar);
        assert!(config.allow_clone_other_avatars);
        assert!(config.no_npc_group);
        assert_eq!(module.max_npcs_per_scene(), DEFAULT_MAX_NPCS_PER_SCENE);
        assert_eq!(module.max_npcs_per_scene(), 40);
    }

    /// A missing section, and a section with `Enabled` false, both leave the
    /// flags at `None` and the cap at its field initial (58–60, 74).
    #[test]
    fn a_disabled_module_keeps_none_flags_and_the_initial_cap() {
        let config = NpcModuleConfig::disabled();
        assert!(!config.enabled);
        assert!(!config.allow_not_owned);
        assert!(!config.allow_sense_as_avatar);
        assert!(!config.allow_clone_other_avatars);
        assert!(!config.no_npc_group);
        assert_eq!(config.max_npcs_per_scene, 40);
        assert!(!NpcModule::new(config).enabled());
    }

    /// `m_MaxNumberNPCperScene > 0` (162): 0 and every negative value are
    /// unlimited, as the shipped ini comment says (2833–2835). The unlimited
    /// branch reports nothing, so this test never touches the counter.
    #[test]
    fn a_zero_or_negative_cap_is_unlimited() {
        for max in [0, -1, -7, i32::MIN] {
            let module = NpcModule::new(NpcModuleConfig {
                max_npcs_per_scene: max,
                ..NpcModuleConfig::default()
            });
            assert!(module.cap_allows(0), "cap {max} admits none");
            assert!(module.cap_allows(usize::MAX), "cap {max} must be unlimited");
        }
    }

    /// The whole cap gate, in one test because the refusals move a
    /// process-global counter: past the `> 0` gate the test is
    /// `count >= cap` (164), so the cap is reached at the cap and not past
    /// it, and every refusal reports `region.npc-cap` once while an admitted
    /// create is silent.
    #[test]
    fn the_cap_gate_refuses_at_the_cap_and_reports_it() {
        let before = limit_hits(NPC_CAP);
        let module = NpcModule::new(NpcModuleConfig {
            max_npcs_per_scene: 7,
            ..NpcModuleConfig::default()
        });
        assert!(module.cap_allows(6));
        assert_eq!(limit_hits(NPC_CAP), before, "an admitted create is silent");
        assert!(!module.cap_allows(7));
        assert_eq!(limit_hits(NPC_CAP), before + 1, "the refusal reports once");
        assert!(!module.cap_allows(8));
        assert_eq!(limit_hits(NPC_CAP), before + 2);
        // The shipped cap is the field initial, not unlimited.
        let shipped = NpcModule::default();
        assert!(shipped.cap_allows(39));
        assert!(!shipped.cap_allows(40));
        assert_eq!(limit_hits(NPC_CAP), before + 3);
    }

    /// `ferroan_limit_hits_total{limit="region.npc-cap",action="refuse"}`.
    fn limit_hits(id: &str) -> u64 {
        let prefix = format!("ferroan_limit_hits_total{{limit=\"{id}\",action=\"refuse\"}} ");
        for line in ferroan_diag::metrics().lines() {
            if let Some(rest) = line.strip_prefix(&prefix) {
                return rest.parse().expect("the counter is a number");
            }
        }
        0
    }
}

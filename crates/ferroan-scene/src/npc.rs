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
//      gate 78–82, the cap test inside `CreateNPC` 162–166, `CreateNPC`'s
//      body 151–244 with the avatar-id collision refusal 171–176,
//      `SetNPCAppearance` 121–149, `DeleteNPC` 417–449, `IsNPC` 108–119,
//      `GetNPC` 406–415 and `GetOwner` 394–404)
//   Source/OpenSim.Region.OptionalModules/World/NPC/NPCAvatar.cs
//     (the two constructors 74–99, `AgentId` 571–575, `Name` 597–600,
//      `Born`/`ActiveGroupId`/`CircuitCode`/`OwnerID`/`SenseAsAgent`)
//   Source/OpenSim.Region.Framework/Scenes/AgentCircuitData.cs and
//     Source/OpenSim.Framework/AgentCircuitManager.cs (`AddNewCircuit` 85–96,
//      `GetAgentCircuitData` 142–157, `RemoveCircuit` 111–140)
//   Source/OpenSim.Region.Framework/Scenes/Scene.cs (`AddNewAgent` 3382,
//      `CloseAgent` 5286–5355, `RemoveClient` 4009–4129)
//   Source/OpenSim.Region.Framework/Scenes/ScenePresence.cs
//     (`CompleteMovement` 2325, the NPC attachment rez 2531–2546,
//      `LocalId = m_scene.AllocateLocalId()` 1204, `Grouptitle` 704–709)
//   Source/OpenSim.Region.Framework/Interfaces/INPCModule.cs
//     (`NPCOptionsFlags` 35–43, the `INPCModule` surface 100–200)
//   Source/OpenSim.Region.Framework/Interfaces/IAttachmentsModule.cs
//     (`RezAttachments` 60, `DeleteAttachmentsFromScene`)
//   Source/OpenSim.Framework/PresenceType.cs (`PresenceType` 32–36)
//   Source/OpenSim.Region.OptionalModules/World/NPC/BotManager.cs
//     (`Initialise` 184–197, the same `[NPC]` test the bot module takes)
//   Source/OpenSim.Server.RegionServer/AppData/RegionServerDefaults.ini
//     (the shipped `[NPC]` section 2829–2850, every key commented)
//   KanikaBreed/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// The bot module's session is P5.45, and the NPC's move, sit, chat and
// permissions are P5.42 to P5.44; none of those is ported here. The presence's
// absence from the grid presence and grid-user reports is structural in
// Ferroan: a seated NPC gets no viewer circuit, so neither detector's
// `OnMakeRootAgent` path is reached (`PresenceDetector.cs` 64–87 and
// `ActivityDetector.cs` 67–93, each returning on `sp.IsNPC` before it reports).
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The region's NPC module: which `[NPC]` section enables it, the per-scene
//! creation cap, the presence kind an NPC seats as (Q627), and the create,
//! appearance-change and delete paths an NPC's life runs through (Q628).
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
//! count from its caller, and the create supplies it: every root presence,
//! viewers and created NPCs included.
//!
//! [`NpcCreate`] is the door input the frame's create runs: the cap gate,
//! the agent-id collision refusal (171–176), the seat `AddNewAgent` makes
//! (228), the arrival `CompleteMovement` gives it (234 — root promotion and
//! the announcement every other viewer gets), the attachments rez the arrival
//! runs through the [`NpcAttachments`] door (2531–2546, `None` until the
//! attachments rows P2.13a–g install one), and the in-memory record the
//! module keeps (232–236). The frame's delete door is the close:
//! `CloseAgent` and the record's removal (417–449). Nothing either writes
//! goes to the region store: the pin's `CreateNPC`, `DeleteNPC`, `CloseAgent`
//! and `RemoveClient` contain no persistence call, and the frame's create and
//! delete touch no store channel.

use ferroan_diag::{Kind, NPC_CAP};
use uuid::Uuid;

/// `NPCModule.cs` 48: the field initial, and the `GetInt` default at 74.
pub const DEFAULT_MAX_NPCS_PER_SCENE: i32 = 40;

/// The route the create door reports under: the cap refusal
/// (`NPCModule.cs` 162–166, the pin's `return UUID.Zero`), and the two input
/// bounds the door charges (Q628).
pub(crate) const CREATE_ROUTE: &str = "npc.create";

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
    /// count (`Scene.cs` 5708–5711, TB308); the count is the caller's, and
    /// the frame's create supplies it as every root presence, viewers and
    /// created NPCs included (Q628). A refusal reports `region.npc-cap`.
    pub fn cap_allows(&self, current: usize) -> bool {
        let max = self.config.max_npcs_per_scene;
        // The gate is `> 0`, so `max` fits a `u64` here without a cast that
        // could wrap.
        if max > 0 && current as i64 >= i64::from(max) {
            ferroan_diag::refuse(
                NPC_CAP,
                Kind::Hard,
                max as u64,
                current as u64,
                CREATE_ROUTE,
            );
            return false;
        }
        true
    }
}

/// The door route an appearance-change refusal reports under.
pub(crate) const SET_APPEARANCE_ROUTE: &str = "npc.set-appearance";

/// The visual-parameter and baked-texture bytes one NPC appearance may carry
/// in total, the bound [`appearance_within_bound`] charges before any of it is
/// kept (Q628, `region.npc-appearance-bytes`).
pub(crate) const APPEARANCE_BYTES: u64 = 1024 * 1024;

/// The bytes one NPC name or group title may carry at the create door (Q628,
/// `region.npc-name-bytes`).
pub(crate) const NAME_BYTES: usize = 255;

/// The appearance an [`NpcCreate`] or an appearance change carries: the fields
/// `CreateAvatarUpdateBlock` and `SendAppearanceToAgentNF` read off
/// `ScenePresence.Appearance` (`LLClientView.cs` 7524,
/// `ScenePresence.cs` 4571–4600). The pin copies the whole `AvatarAppearance`
/// (`new AvatarAppearance(appearance, true)`, `NPCModule.cs` 137–139,
/// 204–212); Ferroan's stand-in carries the four appearance fields the packets
/// read, with the name and the title the presence carries beside them.
#[derive(Clone, Debug, PartialEq)]
pub struct NpcAppearance {
    /// `AvatarAppearance.VisualParams`, as the look's parameter bytes.
    pub visual_params: Vec<u8>,
    /// `AvatarAppearance.Texture.GetBakesBytes`, the baked texture entry.
    pub texture: Vec<u8>,
    /// `AvatarAppearance.AvatarSize`, the Z of the size — the look's height.
    pub height: f32,
    /// `AvatarAppearance.AvatarPreferencesHoverZ`, the look's hover.
    pub hover: f32,
}

/// The door input of the frame's create: one `NPCModule.CreateNPC` call
/// (`NPCModule.cs` 158–160, the ten-argument overload the seven-argument one
/// at 151–156 delegates to with a zero agent id, an empty group title and a
/// zero group id).
#[derive(Clone, Debug)]
pub struct NpcCreate {
    /// The caller-chosen agent id, or `None` to draw one: `UUID.Random()`
    /// (`NPCAvatar.cs` 80) on the pin's zero-id path. A chosen id that a
    /// presence already holds is refused (171–176); a drawn id is never
    /// checked, as the pin's comment at 168–170 says it never collides.
    pub agent_id: Option<Uuid>,
    /// `firstname` (159): the record's and the presence's first name.
    pub first_name: String,
    /// `lastname` (159).
    pub last_name: String,
    /// `position` (159): the pose the seat is built with, before the arrival's
    /// `CompleteMovement` landing-point rule runs on it.
    pub position: [f32; 3],
    /// `owner` (159): stored on the record (`NPCAvatar.cs` 88, 96).
    pub owner: Uuid,
    /// `senseAsAgent` (160): stored on the record (`NPCAvatar.cs` 89, 97).
    pub sense_as_agent: bool,
    /// `groupTitle` (159): the group title the presence carries, set on it
    /// after the arrival announces (`NPCModule.cs` 235 — the arrival's block
    /// goes out before the title is stored, so it reads empty).
    pub group_title: String,
    /// `groupID` (159): the record's active group (`NPCModule.cs` 233).
    pub group_id: Uuid,
    /// `appearance` (160): copied onto the circuit data and the presence
    /// (204–212), and replaced as a whole by an appearance change (137–139).
    pub appearance: NpcAppearance,
}

/// The module's in-memory record for one NPC: the `m_avatars` entry
/// (`NPCModule.cs` 45, 236) and the fields `NPCAvatar` carries for the
/// module's own reads — `OwnerID` (`NPCAvatar.cs` 88, 96, read by `GetOwner`
/// at 394–404 and `CheckPermissions` at 482–486), `SenseAsAgent` (89, 97),
/// `Born` (`NPCModule.cs` 232), `CircuitCode` (198) and `ActiveGroupId`
/// (233). The appearance and the local id ride the presence instead, as
/// `ScenePresence.Appearance` and `ScenePresence.LocalId` do
/// (`ScenePresence.cs` 1204 and `Scene.cs` 3436's
/// `CreateAndAddChildScenePresence(client, aCircuit.Appearance, type)`); the
/// frame keeps that seat beside this record.
#[derive(Clone, Debug)]
pub struct NpcRecord {
    pub first_name: String,
    pub last_name: String,
    pub owner: Uuid,
    pub sense_as_agent: bool,
    /// `NPCAvatar.Born` (`NPCModule.cs` 232): the pin stores
    /// `DateTime.UtcNow.ToString()`, a culture-dependent string only the bot
    /// module reads (P5.45). Ferroan keeps the instant as milliseconds since
    /// the Unix epoch; no packet carries it.
    pub born_ms: i64,
    /// `npcAvatar.CircuitCode` and `acd.circuitcode` (198, 206): the pin draws
    /// `(uint)Random.Shared.Next(0, int.MaxValue)` (197), whose upper bound is
    /// exclusive — the value is below `int.MaxValue`, never at it. Ferroan
    /// masks the low 31 bits of a random v4 UUID and redraws the one value the
    /// mask can still return, `int.MaxValue` itself, so the range is the pin's;
    /// nothing on the wire reads it.
    pub circuit_code: u32,
    /// `npcAvatar.ActiveGroupId` (233).
    pub active_group_id: Uuid,
}

/// The attachments door the NPC paths reach through, as
/// `SetNPCAppearance` reaches `scene.AttachmentsModule`
/// (`NPCModule.cs` 132–133, 142–143) and the arrival rez's an NPC's
/// attachments through `Scene.AttachmentsModule.RezAttachments`
/// (`ScenePresence.cs` 2531–2546). The pin gates both on the module's
/// presence; Ferroan's frame holds `None` until the attachments rows
/// (P2.13a–g, Q571) install one, and both paths then run the pin's
/// null-module case: no attachment is rezzed or removed, and the create and
/// the appearance change still complete. The damage listener's door is the
/// same shape for the same reason (`docs/found/Q572.md`). One difference is
/// recorded, not reproduced: the pin rez's a create's attachments on a
/// thread-pool thread (`Util.FireAndForget`, 2536–2541) so `CreateNPC`
/// returns before they exist, while the frame thread would call this door
/// inline. With no door installed nothing observes the difference, and
/// P2.13's row settles it.
pub trait NpcAttachments: Send + Sync {
    /// `IAttachmentsModule.RezAttachments` (`IAttachmentsModule.cs` 52–60):
    /// rez the presence's attachments from its appearance. The create's
    /// arrival calls it (`ScenePresence.cs` 2531–2546) and an appearance
    /// change calls it after the replacement (`NPCModule.cs` 142–143).
    fn rez_attachments(&self, agent: Uuid);
    /// `IAttachmentsModule.DeRezAttachments` (`IAttachmentsModule.cs` 62–71):
    /// the closing presence's attachments, changes saved. `RemoveClient`
    /// calls it for a leaving root (`Scene.cs` 4083) while the presence is
    /// still seated — the removals follow (4110–4111). Ferroan's frame keeps
    /// that order, but the door takes the agent id, not a live
    /// `IScenePresence`, so an implementation cannot resolve the presence
    /// itself.
    fn derez_attachments(&self, agent: Uuid);
    /// `IAttachmentsModule.DeleteAttachmentsFromScene` (`IAttachmentsModule.cs`
    /// 73–84): every attachment out of the scene. `SetNPCAppearance` calls it
    /// with `silent: false` before the replacement (`NPCModule.cs` 132–133).
    fn delete_attachments_from_scene(&self, agent: Uuid, silent: bool);
}

/// Charge the appearance bound before any of `appearance` is kept: the total
/// of the visual-parameter and texture bytes against
/// [`APPEARANCE_BYTES`], reporting `region.npc-appearance-bytes` under
/// `route` and answering false past it. The pin's module reads no cap; the
/// bound is Ferroan's (Q628, `docs/LIMITS.md`).
pub(crate) fn appearance_within_bound(appearance: &NpcAppearance, route: &str) -> bool {
    // The lengths are added as u64; each alone already fits it.
    let total = u64::try_from(appearance.visual_params.len())
        .unwrap_or(u64::MAX)
        .saturating_add(u64::try_from(appearance.texture.len()).unwrap_or(u64::MAX));
    if total > APPEARANCE_BYTES {
        ferroan_diag::refuse(
            ferroan_diag::NPC_APPEARANCE_BYTES,
            Kind::Hard,
            APPEARANCE_BYTES,
            total,
            route,
        );
        return false;
    }
    true
}

/// Charge the name bound before any of the three strings is kept: each of
/// `first_name`, `last_name` and `group_title` against [`NAME_BYTES`],
/// reporting `region.npc-name-bytes` under `route` and answering false on the
/// first string past it. Only the create door takes names; the pin's module
/// reads no cap (Q628, `docs/LIMITS.md`).
pub(crate) fn names_within_bound(
    first_name: &str,
    last_name: &str,
    group_title: &str,
    route: &str,
) -> bool {
    for text in [first_name, last_name, group_title] {
        if text.len() > NAME_BYTES {
            ferroan_diag::refuse(
                ferroan_diag::NPC_NAME_BYTES,
                Kind::Hard,
                NAME_BYTES as u64,
                text.len() as u64,
                route,
            );
            return false;
        }
    }
    true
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
        // The counter is process-global and Q628's frame-thread create gate
        // moves it too, so the before/after readings hold the lock every
        // counter-reading test takes (`crate::parcels::limits_lock`).
        let _lock = crate::parcels::limits_lock();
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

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
//   Source/OpenSim.Framework/SimStats.cs
//   Source/OpenSim.Region.Framework/Scenes/SimStatsReporter.cs
//   Source/OpenSim.Region.Framework/Scenes/Scene.cs
//   Source/OpenSim.Region.ScriptEngine.Shared/Api/LSL_Api.cs
//   Source/OpenSim.Region.ClientStack.LindenUDP/LLClientView.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4
// The Q699 division and the fixture it is recorded against cite Pin10
// 7dbaf74dd6d4c520d31875b7e37a31fade29323a; the ported bodies are identical at
// both revisions, and the header names the revision the port followed.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! Script counters for the viewer stat block.
//!
//! `StatsID` is `ScriptMS` 10, `ActiveScripts` 15 and `ScriptEps` 31.
//! The viewer slots are 19, 28 and 37. A report copies each frame's script
//! milliseconds, scales that sum by the per-frame factor, and rounds the
//! event count times the update factor with `MidpointRounding.ToEven`.
//! `ActiveScripts` is the harness count, stored as a float with no rounding.
//! The three blocks are the id and the float, little-endian, in viewer-slot
//! order. [`script_sim_stats_packet`] places those three floats in the
//! `SimStats` datagram `LLClientView.SendSimStats` writes. The region block
//! and time dilation, sim FPS and physics FPS come from the region's report.
//! `SimPhysicsStepMs` stays 20. A counter the reporter does not assign stays 0.
//!
//! One stat does not go out raw. `SendSimStats` splits its loop at
//! `StatsIndex.UnAckedBytes` and writes that slot as kilobytes,
//! `stats.StatsValues[i] / 1024`, while the reporter's array keeps the byte
//! count (`LLClientView.cs` 6144–6152 and `SimStatsReporter.cs` 383 at Pin10
//! `7dbaf74dd6`). [`VIEWER_SLOT_UNACKED_BYTES`] is that slot and
//! [`sim_stats_message`] applies the division, so a region that measures a
//! per-client unacked-byte total puts bytes in and the viewer still reads
//! kilobytes. Nothing measures it here yet, so the field is 0 as it is at the
//! pin, where the total is fed only by `AddPacketsStats` (`Scene.cs` 3719)
//! from a client's ping check.
//!
//! `llGetRegionFPS` returns the sim FPS last copied from the region report.
//! `llGetRegionTimeDilation` returns the physics dilation last copied from
//! the scene. Neither value is computed here.

/// `StatsID.ScriptMS`.
pub const STATS_ID_SCRIPT_MS: u32 = 10;

/// `StatsID.ActiveScripts`.
pub const STATS_ID_ACTIVE_SCRIPTS: u32 = 15;

/// `StatsID.ScriptEps`.
pub const STATS_ID_SCRIPT_EPS: u32 = 31;

/// `StatsIndex.ActiveScripts`, the viewer-array slot.
pub const VIEWER_SLOT_ACTIVE_SCRIPTS: u32 = 19;

/// `StatsIndex.ScriptEps`.
pub const VIEWER_SLOT_SCRIPT_EPS: u32 = 28;

/// `StatsIndex.ScriptMS`.
pub const VIEWER_SLOT_SCRIPT_MS: u32 = 37;

/// `StatsIndex.TimeDilation`.
pub const VIEWER_SLOT_TIME_DILATION: usize = 0;

/// `StatsIndex.SimFPS`.
pub const VIEWER_SLOT_SIM_FPS: usize = 1;

/// `StatsIndex.PhysicsFPS`.
pub const VIEWER_SLOT_PHYSICS_FPS: usize = 2;

/// `StatsIndex.SimPhysicsStepMs`. The reporter writes 20.
pub const VIEWER_SLOT_PHYSICS_STEP_MS: usize = 22;

/// `StatsIndex.AgentUpdates`.
pub const VIEWER_SLOT_AGENT_UPDATES: usize = 3;

/// `StatsIndex.Agents`, `SceneGraph.GetRootAgentCount`.
pub const VIEWER_SLOT_AGENTS: usize = 4;

/// `StatsIndex.ChildAgents`, `SceneGraph.GetChildAgentCount`.
pub const VIEWER_SLOT_CHILD_AGENTS: usize = 5;

/// `StatsIndex.TotalPrim`, `SceneGraph.GetTotalObjectsCount`.
pub const VIEWER_SLOT_TOTAL_PRIM: usize = 6;

/// `StatsIndex.ActivePrim`, `SceneGraph.GetActiveObjectsCount`.
pub const VIEWER_SLOT_ACTIVE_PRIM: usize = 7;

/// `StatsIndex.UnAckedBytes`, the one viewer slot the sender rescales.
///
/// The reporter's array holds `m_unAckedBytes`, a byte count
/// (`SimStatsReporter.cs` 383 at Pin10 `7dbaf74dd6`). `SendSimStats` writes
/// that slot as kilobytes and every other stat raw.
pub const VIEWER_SLOT_UNACKED_BYTES: usize = 15;

/// The divisor `SendSimStats` applies to the unacked-byte count: the viewer
/// stat is in kilobytes, the reporter's array is in bytes.
const UNACKED_BYTES_PER_KILOBYTE: f32 = 1024.0;

/// `RegionInfo.ObjectCapacity` on `new RegionInfo()`. `RegionInfo.cs` line 83.
pub const REGION_OBJECT_CAPACITY: u32 = 15_000;

/// `SimPhysicsStepMs` in the viewer packet. `SimStatsReporter` assigns 20.
pub const PHYSICS_STEP_MS: f32 = 20.0;

/// `StatsIndexID` for the 41 viewer stats, in send order.
///
/// `LLClientView.SendSimStats` writes this prefix and stops at
/// `StatsIndex.ViewerArraySize`.
pub const VIEWER_STAT_IDS: [u32; 41] = [
    0, 1, 2, 3, 13, 14, 11, 12, 4, 5, 7, 9, 6, 17, 18, 24, 8, 19, 20, 15, 33, 32, 27, 21, 22, 23,
    25, 26, 31, 38, 34, 35, 36, 37, 39, 40, 30, 10, 16, 28, 29,
];

/// One frame's script execution, in stopwatch ticks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameTicks {
    /// Elapsed stopwatch ticks for this frame.
    pub ticks: i64,
    /// `Stopwatch.Frequency` for those ticks. Zero yields zero milliseconds.
    pub frequency: i64,
}

/// The inputs of one stats report.
#[derive(Clone, Debug, PartialEq)]
pub struct ScriptInputs {
    /// Running scripts. This is the level, not a counter that resets.
    pub active: i32,
    /// Frames since the previous report. Each frame is converted, then added.
    pub frames: Vec<FrameTicks>,
    /// `perframefactor` from the reporter.
    pub per_frame_factor: f32,
    /// Events since the previous report.
    pub events: i32,
    /// `updateTimeFactor` from the reporter.
    pub update_time_factor: f32,
}

/// The three floats placed on the viewer stat block.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScriptWire {
    /// `StatsIndex.ActiveScripts`.
    pub active_scripts: f32,
    /// `StatsIndex.ScriptMS`.
    pub script_ms: f32,
    /// `StatsIndex.ScriptEps`.
    pub script_eps: f32,
}

/// `(ticks * 1000) / frequency`, toward zero.
///
/// A zero frequency is not `Stopwatch.Frequency`. It yields 0.
pub fn execution_millis(ticks: i64, frequency: i64) -> i64 {
    if frequency == 0 {
        return 0;
    }
    ticks.wrapping_mul(1_000).wrapping_div(frequency)
}

/// `m_scriptTimeMS` after `*= perframefactor`.
///
/// Each frame's millisecond count is converted to `f32` before the add, which
/// is `AddFrameStats` receiving the `long` from `GetAndResetScriptExecutionTime`.
pub fn accumulated_script_ms(frames: &[FrameTicks], per_frame_factor: f32) -> f32 {
    let mut sum = 0.0_f32;
    for frame in frames {
        sum += execution_millis(frame.ticks, frame.frequency) as f32;
    }
    sum * per_frame_factor
}

/// `(float)Math.Round(events * updateTimeFactor)`.
///
/// The multiply is `float`. `Math.Round` takes that value as `double` and
/// rounds ties to even. The result is stored as `float`.
pub fn script_eps(events: i32, update_time_factor: f32) -> f32 {
    let product = f64::from((events as f32) * update_time_factor);
    product.round_ties_even() as f32
}

/// The three floats for one report.
pub fn script_stats(inputs: &ScriptInputs) -> ScriptWire {
    ScriptWire {
        active_scripts: inputs.active as f32,
        script_ms: accumulated_script_ms(&inputs.frames, inputs.per_frame_factor),
        script_eps: script_eps(inputs.events, inputs.update_time_factor),
    }
}

/// One viewer stat: `u32` id, then `f32`, both little-endian.
pub fn stat_block(id: u32, value: f32) -> [u8; 8] {
    let mut out = [0_u8; 8];
    out[..4].copy_from_slice(&id.to_le_bytes());
    out[4..].copy_from_slice(&value.to_le_bytes());
    out
}

/// Active scripts, then script events per second, then script milliseconds.
///
/// That is viewer-slot order. [`script_sim_stats_packet`] is the datagram.
pub fn script_stat_blocks(wire: &ScriptWire) -> [u8; 24] {
    let mut out = [0_u8; 24];
    out[..8].copy_from_slice(&stat_block(STATS_ID_ACTIVE_SCRIPTS, wire.active_scripts));
    out[8..16].copy_from_slice(&stat_block(STATS_ID_SCRIPT_EPS, wire.script_eps));
    out[16..].copy_from_slice(&stat_block(STATS_ID_SCRIPT_MS, wire.script_ms));
    out
}

/// Region words and the viewer stats the reporter fills beside the script fields.
///
/// `LLClientView.SendSimStats` copies `ObjectCapacity` and the stats array.
/// Time dilation, sim FPS and physics FPS are `SimStatsReporter` lines 368–370.
/// Values are in the reporter's viewer-slot order and wire units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RegionReport {
    /// `RegionInfo.RegionLocX`. The short constructor leaves this 0.
    pub region_x: u32,
    /// `RegionInfo.RegionLocY`. The short constructor leaves this 0.
    pub region_y: u32,
    /// `IEstateModule.GetRegionFlags`, the word the report sends at offset 18.
    /// The recording carries the pinned module's value for each case's
    /// settings pair, and 0 where the short scene has no estate module.
    pub region_flags: u32,
    /// `RegionInfo.ObjectCapacity`.
    pub object_capacity: u32,
    /// Complete viewer report before adding the script account.
    pub viewer_stats: [f32; VIEWER_STAT_IDS.len()],
}

/// What the region supplies to one report, besides the three script fields.
///
/// `statsHeartBeat` (`SimStatsReporter.cs` 365–375 and 405–409) reads the
/// region words from `RegionInfo` and the estate module, the frame values
/// from the closed interval, and the agent and object counts from the scene
/// graph at report time.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RegionInputs {
    /// `RegionInfo.RegionLocX`, in region units.
    pub region_x: u32,
    /// `RegionInfo.RegionLocY`, in region units.
    pub region_y: u32,
    /// `IEstateModule.GetRegionFlags`.
    pub region_flags: u32,
    /// `RegionInfo.ObjectCapacity`.
    pub object_capacity: u32,
    /// `StatsIndex.TimeDilation`, already rounded by the reporter.
    pub time_dilation: f32,
    /// `StatsIndex.SimFPS`, already rounded.
    pub sim_fps: f32,
    /// `StatsIndex.PhysicsFPS`, already rounded.
    pub physics_fps: f32,
    /// `StatsIndex.SimPhysicsStepMs`. The reporter writes 20.
    pub physics_step_ms: f32,
    /// `m_agentUpdates` over the interval.
    pub agent_updates: i32,
    /// `updateTimeFactor`, one over the interval's seconds.
    pub update_time_factor: f32,
    /// `GetRootAgentCount`.
    pub root_agents: i32,
    /// `GetChildAgentCount`.
    pub child_agents: i32,
    /// `GetTotalObjectsCount`: every part in the scene.
    pub total_prims: i32,
    /// `GetActiveObjectsCount`: `m_physicalPrim`, the parts with a physical actor.
    pub active_prims: i32,
}

impl RegionReport {
    /// The reporter's array before the script fields, with the region words.
    /// A value the region does not supply stays 0.
    pub fn from_inputs(inputs: &RegionInputs) -> Self {
        let mut viewer_stats = [0.0; VIEWER_STAT_IDS.len()];
        viewer_stats[VIEWER_SLOT_TIME_DILATION] = inputs.time_dilation;
        viewer_stats[VIEWER_SLOT_SIM_FPS] = inputs.sim_fps;
        viewer_stats[VIEWER_SLOT_PHYSICS_FPS] = inputs.physics_fps;
        // `m_agentUpdates * updateTimeFactor`: an int times a float.
        viewer_stats[VIEWER_SLOT_AGENT_UPDATES] =
            inputs.agent_updates as f32 * inputs.update_time_factor;
        viewer_stats[VIEWER_SLOT_AGENTS] = inputs.root_agents as f32;
        viewer_stats[VIEWER_SLOT_CHILD_AGENTS] = inputs.child_agents as f32;
        viewer_stats[VIEWER_SLOT_TOTAL_PRIM] = inputs.total_prims as f32;
        viewer_stats[VIEWER_SLOT_ACTIVE_PRIM] = inputs.active_prims as f32;
        viewer_stats[VIEWER_SLOT_PHYSICS_STEP_MS] = inputs.physics_step_ms;
        Self {
            region_x: inputs.region_x,
            region_y: inputs.region_y,
            region_flags: inputs.region_flags,
            object_capacity: inputs.object_capacity,
            viewer_stats,
        }
    }
}

/// The `SimStats` body `SendSimStats` writes, before the circuit stamps a sequence.
///
/// Slot [`VIEWER_SLOT_UNACKED_BYTES`] goes out as kilobytes and the other forty
/// stats raw, as the sender's split loop writes them. The array itself keeps
/// the byte count.
pub fn sim_stats_message(
    region: &RegionReport,
    wire: &ScriptWire,
) -> ferroan_protocol::msgs::SimStats {
    let mut values = region.viewer_stats;
    values[VIEWER_SLOT_ACTIVE_SCRIPTS as usize] = wire.active_scripts;
    values[VIEWER_SLOT_SCRIPT_EPS as usize] = wire.script_eps;
    values[VIEWER_SLOT_SCRIPT_MS as usize] = wire.script_ms;
    let stat = VIEWER_STAT_IDS
        .iter()
        .zip(values)
        .enumerate()
        .map(
            |(slot, (&stat_id, stat_value))| ferroan_protocol::msgs::sim_stats::Stat {
                stat_id,
                // `SendSimStats` splits its loop at `StatsIndex.UnAckedBytes` and
                // writes that one stat as `stats.StatsValues[i] / 1024`
                // (`LLClientView.cs` 6144–6152 at Pin10 `7dbaf74dd6`): the viewer
                // stat is in kilobytes, while the reporter's array — and so
                // `RegionReport.viewer_stats` — keeps the byte count for the
                // monitor values a later row reads. Every other stat goes raw.
                stat_value: if slot == VIEWER_SLOT_UNACKED_BYTES {
                    stat_value / UNACKED_BYTES_PER_KILOBYTE
                } else {
                    stat_value
                },
            },
        )
        .collect();
    ferroan_protocol::msgs::SimStats {
        region: ferroan_protocol::msgs::sim_stats::Region {
            region_x: region.region_x,
            region_y: region.region_y,
            region_flags: region.region_flags,
            object_capacity: region.object_capacity,
        },
        stat,
        pid_stat: ferroan_protocol::msgs::sim_stats::PidStat { pid: 0 },
        region_info: Vec::new(),
        omitted_trailing_blocks: 0,
    }
}

/// The `SimStats` datagram `SendSimStats` queues before the circuit stamps a sequence.
///
/// The header sequence is 0. Forty-one stats follow in `StatsIndex` order.
/// [`PHYSICS_STEP_MS`] is slot 22. The three script floats come from `wire`.
/// The extended region block is present and empty.
pub fn script_sim_stats_packet(region: &RegionReport, wire: &ScriptWire) -> Vec<u8> {
    let message = sim_stats_message(region, wire);
    let mut out = Vec::new();
    ferroan_protocol::build_packet(&message, 0, false, false, &[], &mut out);
    out
}

/// The sim FPS and the physics dilation a frame already measured.
///
/// `sim_fps` is `StatsReport.sim_fps`. `time_dilation` is
/// `DilationWindow::time_dilation`, which is what `llGetRegionTimeDilation` reads.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RegionClock {
    /// `LastReportedSimFPS`.
    pub sim_fps: f32,
    /// `PhysicsScene.TimeDilation`.
    pub time_dilation: f32,
}

/// The held count, the script time and the event count.
///
/// Time and events reset on [`Self::report`], as the reporter resets them
/// after it reads them. The script thread sets the running count from the
/// scripts it holds before each report.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct ScriptAccount {
    running: i32,
    /// `Scene.m_scriptExecutionTime`: ticks since the last frame fold.
    pending_ticks: i64,
    script_time_ms: f32,
    events: i32,
    sim_fps: f32,
    time_dilation: f32,
}

impl ScriptAccount {
    /// No running scripts, and no stored region clock.
    pub fn new() -> Self {
        Self::default()
    }

    /// The count `GetActiveScriptsCount` would return.
    pub fn set_running(&mut self, count: i32) {
        self.running = count;
    }

    /// One frame. Convert these ticks once, as `GetAndResetScriptExecutionTime`
    /// does. `events` is `AddScriptEvents` for that frame and may be zero.
    /// Ticks from several script runs in that frame are already summed.
    pub fn add_execution(&mut self, ticks: i64, frequency: i64, events: i32) {
        self.script_time_ms += execution_millis(ticks, frequency) as f32;
        self.events = self.events.wrapping_add(events);
    }

    /// One finished event: `AddScriptEvents(1)` now, and its ticks wait for
    /// the frame fold, as `Interlocked.Add(ref m_scriptExecutionTime, ticks)`.
    pub fn note_event(&mut self, ticks: i64) {
        self.pending_ticks = self.pending_ticks.saturating_add(ticks);
        self.events = self.events.wrapping_add(1);
    }

    /// `GetAndResetScriptExecutionTime` once per frame: the ticks since the
    /// previous frame become whole milliseconds once, then reset.
    pub fn end_frame(&mut self, frequency: i64) {
        let ticks = std::mem::take(&mut self.pending_ticks);
        self.add_execution(ticks, frequency, 0);
    }

    /// Store the sim FPS and the time dilation the frame already computed.
    pub fn set_region_clock(&mut self, sim_fps: f32, time_dilation: f32) {
        self.sim_fps = sim_fps;
        self.time_dilation = time_dilation;
    }

    /// `llGetRegionFPS`. The stored sim FPS, unchanged.
    pub fn region_fps(&self) -> f32 {
        self.sim_fps
    }

    /// `llGetRegionTimeDilation`. The stored dilation, unchanged.
    pub fn region_time_dilation(&self) -> f32 {
        self.time_dilation
    }

    /// The three floats, then the script time and the event count go back to zero.
    pub fn report(&mut self, per_frame_factor: f32, update_time_factor: f32) -> ScriptWire {
        let wire = ScriptWire {
            active_scripts: self.running as f32,
            script_ms: self.script_time_ms * per_frame_factor,
            script_eps: script_eps(self.events, update_time_factor),
        };
        self.script_time_ms = 0.0;
        self.events = 0;
        wire
    }
}

#[cfg(test)]
mod tests {
    use super::ScriptAccount;

    #[test]
    fn two_sub_millisecond_frames_stay_at_zero_milliseconds() {
        let mut account = ScriptAccount::new();
        account.set_running(1);
        account.add_execution(6_000, 10_000_000, 1);
        account.add_execution(6_000, 10_000_000, 1);
        let wire = account.report(1.0, 1.0);
        assert_eq!(wire.script_ms.to_bits(), 0);
        assert_eq!(wire.script_eps.to_bits(), 2.0_f32.to_bits());
    }

    #[test]
    fn events_are_counted_apart_from_the_frame() {
        let mut account = ScriptAccount::new();
        account.add_execution(1_000_000_000, 1_000_000_000, 0);
        let timed = account.report(1.0, 1.0);
        assert_eq!(timed.script_ms.to_bits(), 1_000.0_f32.to_bits());
        assert_eq!(timed.script_eps.to_bits(), 0.0_f32.to_bits());
        account.add_execution(0, 1, 3);
        let many = account.report(1.0, 1.0);
        assert_eq!(many.script_ms.to_bits(), 0);
        assert_eq!(many.script_eps.to_bits(), 3.0_f32.to_bits());
    }

    /// Two runs of 0.6 ms in one frame are one millisecond. Two frames of
    /// 0.6 ms each are none, as `GetAndResetScriptExecutionTime` truncates.
    #[test]
    fn runs_in_one_frame_are_summed_before_the_fold() {
        let mut account = ScriptAccount::new();
        account.note_event(600_000);
        account.note_event(600_000);
        account.end_frame(1_000_000_000);
        let one = account.report(1.0, 1.0);
        assert_eq!(one.script_ms, 1.0);
        assert_eq!(one.script_eps, 2.0);
        account.note_event(600_000);
        account.end_frame(1_000_000_000);
        account.note_event(600_000);
        account.end_frame(1_000_000_000);
        let none = account.report(1.0, 1.0);
        assert_eq!(none.script_ms, 0.0);
        assert_eq!(none.script_eps, 2.0);
    }
}

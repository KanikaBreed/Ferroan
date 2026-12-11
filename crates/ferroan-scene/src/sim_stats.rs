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
//   Source/OpenSim.Region.Framework/Scenes/SimStatsReporter.cs
//   Source/OpenSim.Region.Framework/Scenes/Scene.cs
//   Source/OpenSim.Region.Framework/Scenes/SceneGraph.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The region's stats reporter.
//!
//! `SimStatsReporter` keeps the frame sums under `m_statsFrameLock` and
//! closes an interval on its own `System.Timers.Timer` every three seconds
//! (`SimStatsReporter.cs` 185–193), not on a frame. [`StatsShared`] is that
//! lock. The frame adds one frame to it per tick (`AddFrameStats`) and
//! refreshes the scene part: the root and child agent counts, the part
//! count, the physical part count, the region words and the root viewers.
//! Each avatar update send adds its recipients (`AddAgentUpdates`), and the
//! report scales that interval count by `updateTimeFactor` and resets it
//! (`SimStatsReporter.cs` 371, 448). [`Reporter`] is the timer.
//! It runs on its own thread, so a stalled frame still gets its report,
//! with no frames and FPS zero, as Pin9's does (`SimStatsReporter.cs`
//! 307–325). Frame time and report time are kept apart: `invFrameElapsed`
//! is the span between the last frames of two reports, and
//! `updateTimeFactor` is the span between two reports (274–279).
//!
//! The report reads the scene part the last frame left. Pin9 reads the
//! scene graph's counters at report time, and those also change only when
//! the scene changes them.
//!
//! The reporter alone sets the FPS `llGetRegionFPS` reads (`lastReportedSimFPS`,
//! `SimStatsReporter.cs` 340–341). The frame hands the script thread only
//! its dilation, so a frame that ran before a report cannot restore an
//! older FPS after it.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use ferroan_physics::{StatsInputs, StatsReport, accumulate_frame, report_stats};
use ferroan_scripting::{RegionInputs, RegionReport, ScriptThread, sim_stats_message};

use crate::avatars::AvatarPacket;
use crate::terse::ViewerFeed;

/// `SimStatsReporter`'s default `m_statsUpdatesEveryMS` (`SimStatsReporter.cs`
/// 96 at Pin10 `7dbaf74dd6`, as the test beside it cites). The pin has no
/// caller of `SetUpdateMS`, so the interval stays three seconds.
pub(crate) const STATS_INTERVAL: Duration = Duration::from_secs(3);

/// The region words and counts one report reads, as the last frame left them.
#[derive(Clone, Default)]
pub(crate) struct LiveScene {
    /// `RegionInfo.RegionLocX`, in region units.
    pub region_x: u32,
    /// `RegionInfo.RegionLocY`, in region units.
    pub region_y: u32,
    /// `IEstateModule.GetRegionFlags`.
    pub region_flags: u32,
    /// `RegionInfo.ObjectCapacity`.
    pub object_capacity: u32,
    /// `GetRootAgentCount`.
    pub root_agents: i32,
    /// `GetChildAgentCount`.
    pub child_agents: i32,
    /// `GetTotalObjectsCount`: every part in the scene.
    pub total_prims: i32,
    /// `GetActiveObjectsCount`: the parts with a physical actor.
    pub active_prims: i32,
    /// `ForEachRootClient` in `Scene.SendSimStatsPackets`: the open root
    /// viewers' feeds.
    pub feeds: Vec<Arc<ViewerFeed>>,
}

/// One closed interval, ready for the script thread.
pub(crate) struct StatsInterval {
    pub report: StatsReport,
    /// `perframefactor`: one over the frames scaled by the FPS factor.
    pub per_frame_factor: f32,
    /// `updateTimeFactor`: one over the seconds since the previous report.
    pub update_time_factor: f32,
    /// `m_agentUpdates`: avatar update recipients since the previous report.
    pub agent_updates: i32,
    pub live: LiveScene,
}

impl StatsInterval {
    /// The reporter's array before the script fields.
    pub fn region(&self) -> RegionReport {
        RegionReport::from_inputs(&RegionInputs {
            region_x: self.live.region_x,
            region_y: self.live.region_y,
            region_flags: self.live.region_flags,
            object_capacity: self.live.object_capacity,
            time_dilation: self.report.time_dilation,
            sim_fps: self.report.sim_fps,
            physics_fps: self.report.physics_fps,
            physics_step_ms: self.report.physics_step_ms,
            agent_updates: self.agent_updates,
            update_time_factor: self.update_time_factor,
            root_agents: self.live.root_agents,
            child_agents: self.live.child_agents,
            total_prims: self.live.total_prims,
            active_prims: self.live.active_prims,
        })
    }
}

/// `m_statsFrameLock`'s fields, the report clock, and the scene part.
pub(crate) struct StatsShared {
    /// `m_statisticsFPSfactor`.
    factor: f32,
    /// `m_fps`: frames since the last report.
    frames: u32,
    /// `m_timeDilation`.
    dilation_sum: f32,
    /// `m_pfps`.
    physics_sum: f32,
    /// `m_FrameStatsTS`: when the last frame was added.
    frame_stamp: Instant,
    /// `m_prevFrameStatsTS`: `m_FrameStatsTS` at the previous report.
    prev_frame_stamp: Instant,
    /// `m_lastUpdateTS`: the previous report.
    last_update: Instant,
    /// `m_agentUpdates`.
    agent_updates: i32,
    live: LiveScene,
}

impl StatsShared {
    /// The constructor: every stamp is now, and nothing is counted.
    pub fn new(factor: f32, now: Instant) -> Self {
        Self {
            factor,
            frames: 0,
            dilation_sum: 0.0,
            physics_sum: 0.0,
            frame_stamp: now,
            prev_frame_stamp: now,
            last_update: now,
            agent_updates: 0,
            live: LiveScene::default(),
        }
    }

    /// `AddFrameStats` for one frame at `now`. The physics contribution is
    /// the frame's, 1.
    pub fn add_frame(&mut self, now: Instant, dilation: f32) {
        accumulate_frame(
            &mut self.frames,
            &mut self.dilation_sum,
            &mut self.physics_sum,
            dilation,
            1.0,
        );
        self.frame_stamp = now;
    }

    /// The scene part the next report reads.
    pub fn set_live(&mut self, live: LiveScene) {
        self.live = live;
    }

    /// `AddAgentUpdates`: an `int +=`, which wraps.
    pub fn add_agent_updates(&mut self, count: i32) {
        self.agent_updates = self.agent_updates.wrapping_add(count);
    }

    /// `statsHeartBeat` at `now`: take and reset the frame sums
    /// (`ResetFrameStats`), then the FPS transform. The agent update count
    /// is read and reset too (`ResetValues`).
    pub fn close(&mut self, now: Instant) -> StatsInterval {
        // `(float)((m_lastUpdateTS - timeTmp) / 1000.0)` and
        // `(float)((m_FrameStatsTS - m_prevFrameStatsTS) / 1000.0)`.
        let update_elapsed = now
            .saturating_duration_since(self.last_update)
            .as_secs_f64() as f32;
        self.last_update = now;
        let frame_elapsed = self
            .frame_stamp
            .saturating_duration_since(self.prev_frame_stamp)
            .as_secs_f64() as f32;
        let frames = self.frames;
        let report = report_stats(StatsInputs {
            frames,
            dilation_sum: self.dilation_sum,
            physics_sum: self.physics_sum,
            frame_elapsed_seconds: frame_elapsed,
            update_elapsed_seconds: update_elapsed,
            factor: self.factor,
        });
        self.frames = 0;
        self.dilation_sum = 0.0;
        self.physics_sum = 0.0;
        self.prev_frame_stamp = self.frame_stamp;
        // `SimStatsReporter.cs` 319–333: no frames leave the factor at 1.
        let scaled = frames as f32 * self.factor;
        let per_frame_factor = if scaled > 0.0 { 1.0 / scaled } else { 1.0 };
        StatsInterval {
            report,
            per_frame_factor,
            update_time_factor: 1.0 / update_elapsed,
            agent_updates: std::mem::take(&mut self.agent_updates),
            live: self.live.clone(),
        }
    }
}

/// Lock the shared sums. A poisoned lock still holds plain numbers.
pub(crate) fn lock(shared: &Mutex<StatsShared>) -> std::sync::MutexGuard<'_, StatsShared> {
    shared.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// Close one interval and hand it to the script thread, which writes the
/// three script fields and sends the packet to each root viewer. The script
/// time and events reset even with no viewer, as the reporter's do.
pub(crate) fn publish(shared: &Mutex<StatsShared>, thread: &ScriptThread, now: Instant) {
    let interval = lock(shared).close(now);
    let region = interval.region();
    let feeds = interval.live.feeds;
    let published = thread.report_interval(
        interval.per_frame_factor,
        interval.update_time_factor,
        interval.report.last_reported_sim_fps,
        move |wire| {
            let message = sim_stats_message(&region, &wire);
            for feed in feeds {
                feed.send_avatar_packet(AvatarPacket::SimStats(Box::new(message.clone())));
            }
        },
    );
    if let Err(error) = published {
        log::error!("ferroan-scene: sim stats: {error}");
    }
}

/// The reporter's timer thread. Dropping it stops and joins the thread.
pub(crate) struct Reporter {
    stop: Option<Sender<()>>,
    handle: Option<JoinHandle<()>>,
}

impl Reporter {
    /// Fire every `interval` from now, as an auto-reset timer does, until
    /// dropped. A frame that stalls does not hold a report back.
    pub fn start(
        shared: Arc<Mutex<StatsShared>>,
        thread: Arc<ScriptThread>,
        interval: Duration,
    ) -> std::io::Result<Self> {
        let (stop, stopped) = mpsc::channel();
        let handle = std::thread::Builder::new()
            .name("ferroan-sim-stats".to_owned())
            .spawn(move || run(&stopped, &shared, &thread, interval))?;
        Ok(Self {
            stop: Some(stop),
            handle: Some(handle),
        })
    }
}

impl Drop for Reporter {
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn run(
    stopped: &Receiver<()>,
    shared: &Mutex<StatsShared>,
    thread: &ScriptThread,
    interval: Duration,
) {
    let mut due = Instant::now() + interval;
    loop {
        let wait = due.saturating_duration_since(Instant::now());
        match stopped.recv_timeout(wait) {
            Err(RecvTimeoutError::Timeout) => {}
            Ok(()) | Err(RecvTimeoutError::Disconnected) => return,
        }
        let now = Instant::now();
        publish(shared, thread, now);
        due += interval;
        if due <= now {
            due = now + interval;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `m_statsUpdatesEveryMS` (`SimStatsReporter.cs` 96 at Pin10
    /// `7dbaf74dd6`), the cadence P5.78's row names. The pin has no caller of
    /// `SetUpdateMS`, so three seconds is the interval a viewer sees, and the
    /// live region test waits eight seconds for the first report because of it.
    #[test]
    fn the_report_interval_is_the_pinned_three_seconds() {
        assert_eq!(STATS_INTERVAL, Duration::from_millis(3000));
    }

    /// The FPS kept between reports is the last interval's unrounded value.
    /// The frame window runs between the last frames of two reports, apart
    /// from the report window. Pin9's per-frame and update factors follow.
    #[test]
    fn a_report_keeps_frame_and_report_time_apart() {
        let start = Instant::now();
        let mut shared = StatsShared::new(1.0, start);
        for i in 1..=4 {
            shared.add_frame(start + Duration::from_millis(700 * i), 0.75);
        }
        let first = shared.close(start + Duration::from_millis(3_000));
        // Frames span 2.8 s of the 3 s report, at least 0.8 of it, so the
        // frame window inverts: 4 / 2.8.
        assert_eq!(
            first.report.last_reported_sim_fps,
            4.0_f32 * (1.0 / 2.8_f32)
        );
        assert_eq!(first.per_frame_factor, 0.25);
        assert_eq!(first.update_time_factor, 1.0 / 3.0_f32);
        assert_eq!(first.report.time_dilation, 0.75);

        // The next frame window is 1.8 s of a 3 s report, under 0.8, so the
        // report window is used instead (`SimStatsReporter.cs` 312–317).
        shared.add_frame(start + Duration::from_millis(4_100), 1.0);
        shared.add_frame(start + Duration::from_millis(4_600), 1.0);
        let second = shared.close(start + Duration::from_millis(6_000));
        assert_eq!(
            second.report.last_reported_sim_fps,
            2.0_f32 * (1.0 / 3.0_f32)
        );
    }

    /// A stalled frame adds nothing, and the report still closes: FPS,
    /// physics FPS and dilation are 0, and the per-frame factor stays 1.
    #[test]
    fn a_stalled_interval_reports_zero_frames() {
        let start = Instant::now();
        let mut shared = StatsShared::new(1.0, start);
        shared.add_frame(start + Duration::from_millis(100), 1.0);
        let _ = shared.close(start + Duration::from_millis(3_000));
        let stalled = shared.close(start + Duration::from_millis(6_000));
        assert_eq!(stalled.report.last_reported_sim_fps, 0.0);
        assert_eq!(stalled.report.sim_fps, 0.0);
        assert_eq!(stalled.report.physics_fps, 0.0);
        assert_eq!(stalled.report.time_dilation, 0.0);
        assert_eq!(stalled.per_frame_factor, 1.0);
    }

    /// The timer publishes with no frame at all: a viewer's feed receives a
    /// `SimStats` whose region words and counts come from the scene part,
    /// and `llGetRegionFPS` follows the report.
    #[test]
    fn the_timer_reports_without_a_frame() {
        let script = Arc::new(ScriptThread::start().unwrap());
        let feed = Arc::new(ViewerFeed::new(crate::terse::AvatarBoard::default()));
        let shared = Arc::new(Mutex::new(StatsShared::new(1.0, Instant::now())));
        lock(&shared).set_live(LiveScene {
            region_x: 1000,
            region_y: 1001,
            region_flags: 4,
            object_capacity: 22,
            root_agents: 1,
            child_agents: 2,
            total_prims: 3,
            active_prims: 2,
            feeds: vec![Arc::clone(&feed)],
        });
        lock(&shared).add_agent_updates(5);
        let reporter = Reporter::start(
            Arc::clone(&shared),
            Arc::clone(&script),
            Duration::from_millis(50),
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let message = loop {
            let packets = feed.take_avatar_packets(8);
            if let Some(AvatarPacket::SimStats(message)) = packets.into_iter().next() {
                break message;
            }
            assert!(Instant::now() < deadline, "no report");
            std::thread::sleep(Duration::from_millis(10));
        };
        drop(reporter);
        assert_eq!(message.region.region_x, 1000);
        assert_eq!(message.region.region_y, 1001);
        assert_eq!(message.region.region_flags, 4);
        assert_eq!(message.region.object_capacity, 22);
        let stat = |id: u32| {
            message
                .stat
                .iter()
                .find(|stat| stat.stat_id == id)
                .unwrap()
                .stat_value
        };
        assert_eq!(stat(13), 1.0, "root agents");
        assert_eq!(stat(14), 2.0, "child agents");
        assert_eq!(stat(11), 3.0, "total prims");
        assert_eq!(stat(12), 2.0, "active prims");
        // Five updates over the first interval, scaled by its own length.
        assert!(stat(3) > 0.0, "agent updates {}", stat(3));
        assert_eq!(stat(1), 0.0, "sim fps");
        assert_eq!(script.region_fps().unwrap(), 0.0);
    }
}

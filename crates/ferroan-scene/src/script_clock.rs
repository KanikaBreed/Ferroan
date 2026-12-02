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
//   Source/OpenSim.Region.ScriptEngine.Shared/Api/LSL_Api.cs
//   Source/OpenSim.Region.Framework/Scenes/Scene.cs
//   Source/OpenSim.Region.Framework/Scenes/SimStatsReporter.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! Copy the region's existing clock onto the script thread.
//!
//! `llGetRegionFPS` reads `LastReportedSimFPS`. `llGetRegionTimeDilation`
//! reads `PhysicsScene.TimeDilation`. Those are the stats transform and the
//! dilation window. This module does not compute a second pair.

use ferroan_physics::{DilationWindow, StatsReport};
use ferroan_scripting::{RegionClock, ScriptThread, ThreadError};

/// The FPS the reporter stored and the dilation the physics scene stores.
pub fn region_clock(window: &DilationWindow, report: &StatsReport) -> RegionClock {
    RegionClock {
        sim_fps: report.sim_fps,
        time_dilation: window.time_dilation(),
    }
}

/// Store that pair on the script thread.
pub fn observe_region_clock(
    thread: &mut ScriptThread,
    clock: RegionClock,
) -> Result<(), ThreadError> {
    thread.set_region_clock(clock)
}

#[cfg(test)]
mod tests {
    use ferroan_physics::{
        DilationWindow, StatsInputs, accumulate_frame, report_stats, statistics_fps_factor,
    };
    use ferroan_scripting::ScriptThread;

    use super::{observe_region_clock, region_clock};

    #[test]
    fn a_changed_frame_reaches_the_script() {
        let mut window = DilationWindow::default();
        let mut frames = 0_u32;
        let mut dilation_sum = 0.0;
        let mut physics_sum = 0.0;
        accumulate_frame(
            &mut frames,
            &mut dilation_sum,
            &mut physics_sum,
            window.time_dilation(),
            1.0,
        );
        let first = report_stats(inputs(frames, dilation_sum, physics_sum));
        let mut thread = ScriptThread::start().expect("script thread");
        observe_region_clock(&mut thread, region_clock(&window, &first)).expect("observe");
        assert_eq!(
            thread.region_fps().expect("fps").to_bits(),
            first.sim_fps.to_bits()
        );
        assert_eq!(
            thread.region_time_dilation().expect("dilation").to_bits(),
            window.time_dilation().to_bits()
        );
        assert_eq!(thread.last_thread(), thread.worker_id());

        window.note_sample(0.0908, 2_000_000, 10_000_000);
        accumulate_frame(
            &mut frames,
            &mut dilation_sum,
            &mut physics_sum,
            window.time_dilation(),
            1.0,
        );
        let second = report_stats(inputs(frames, dilation_sum, physics_sum));
        assert_ne!(second.sim_fps.to_bits(), first.sim_fps.to_bits());
        assert_ne!(window.time_dilation().to_bits(), 1.0_f32.to_bits());
        observe_region_clock(&mut thread, region_clock(&window, &second)).expect("observe again");
        assert_eq!(
            thread.region_fps().expect("fps").to_bits(),
            second.sim_fps.to_bits()
        );
        assert_eq!(
            thread.region_time_dilation().expect("dilation").to_bits(),
            window.time_dilation().to_bits()
        );
        thread.stop().expect("stop");
    }

    fn inputs(frames: u32, dilation_sum: f32, physics_sum: f32) -> StatsInputs {
        StatsInputs {
            frames,
            dilation_sum,
            physics_sum,
            frame_elapsed_seconds: 1.0,
            update_elapsed_seconds: 1.0,
            factor: statistics_fps_factor(false, 0.0908),
        }
    }
}

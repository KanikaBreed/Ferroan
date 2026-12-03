// Copyright (c) Contributors, http://opensimulator.org/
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
// (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF
// THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
//
// The frame gate is ported from Scene.cs. The estate debug request is
// EstateManagementModule.cs. The console key is SceneCommandsModule.cs.
// Cite those files' lines 1-26. The text is
// licenses/OpenSimulator-BSD-3-Clause.txt.

// Copyright (c) 2026 Legion Builds
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.Framework/Scenes/Scene.cs
//   (PhysicsEnabled, lines 98-117; the stored flag, line 961;
//    the prepare and simulate gates, lines 1783-1784 and 1820-1823;
//    scheduled objects and presences, lines 1837-1849)
//   and
//   Source/OpenSim.Region.CoreModules/World/Estate/EstateManagementModule.cs
//   (HandleEstateDebugRegionRequest, lines 1633-1657)
//   and
//   Source/OpenSim.Region.OptionalModules/World/SceneCommands/SceneCommandsModule.cs
//   (the physics key, lines 195-199)
//   and
//   Source/OpenSim.Region.PhysicsModules.Jolt/JoltScene.cs
//   (RegionLoaded, lines 568-586)
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4.
// The startup override remains available under MPL-2.0. The frame gate, the
// estate request and the console key remain available under BSD-3-Clause.
// Both form part of Ferroan's GPL-3.0-or-later work.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors.
// SPDX-License-Identifier: MPL-2.0 AND BSD-3-Clause

//! An interval with physics disabled.
//!
//! The region constructor sets `PhysicsEnabled` from `!DisablePhysics`
//! (`Scene.cs` 961). `JoltScene.RegionLoaded` then sets it true when the
//! module is enabled (`JoltScene.cs` 586), so a stored disable does not
//! survive startup. That is TB162. Ferroan reproduces it (D126).
//!
//! The estate debug request stores `DisablePhysics` and, when the scene
//! commands module is present, sets the physics key to the opposite flag
//! (`EstateManagementModule.cs` 1637 and 1650-1654). The console key parses
//! with `bool.TryParse`, which trims whitespace and NUL, and leaves the flag
//! unchanged when the token does not parse (`SceneCommandsModule.cs` 195-199).
//!
//! One frame with the flag clear does not call simulate. A scheduled object
//! update and a presence update still run. A pending ray and the pose stay as
//! they were. That frame is not one physics step. The region frame applies
//! the same gate to its physics worker. A separate scene that was never
//! disabled does simulate. The same estate request and the same console key
//! turn the flag back on. The next simulate drains the held ray and advances
//! the pose. The ray counter in this capture is the stand-in. The region
//! frame queues a real script ray and a real body, and a failed heartbeat
//! leaves both queued.

/// One scene frame. `simulate_calls` is `UpdatePhysics`. `physics_steps` is
/// the step that simulate would have taken. Object and presence updates are
/// the scheduled passes, which run either way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Interval {
    pub scene_frame: u32,
    pub simulate_calls: u32,
    pub physics_steps: u32,
    pub object_updates: u32,
    pub presence_updates: u32,
    pub pending_rays: u32,
    pub pose: u32,
}

/// `Scene.cs` 961, then `JoltScene.RegionLoaded` when `module_enabled`.
/// Returns `(after_constructor, after_region_loaded)`.
pub fn startup_override(stored_disable: bool, module_enabled: bool) -> (bool, bool) {
    let after_constructor = !stored_disable;
    let after_region_loaded = if module_enabled {
        true
    } else {
        after_constructor
    };
    (after_constructor, after_region_loaded)
}

/// The estate debug request. Without the commands module the stored flag
/// changes and `PhysicsEnabled` does not. With it, the physics key is
/// `(!disablePhysics).ToString()`.
pub fn estate_physics(before: bool, commands_present: bool, disable_physics: bool) -> bool {
    if commands_present {
        let token = if disable_physics { "False" } else { "True" };
        console_physics(before, token)
    } else {
        before
    }
}

/// `Scene.ScriptsEnabled = !disableScripts`. The setter keeps the value when
/// it already matches.
pub fn estate_scripts(before: bool, disable_scripts: bool) -> bool {
    let enabled = !disable_scripts;
    if before == enabled { before } else { enabled }
}

/// The console `physics` key. A token `bool.TryParse` accepts becomes the
/// flag. Any other token leaves `before` in place.
pub fn console_physics(before: bool, token: &str) -> bool {
    match parse_bool(token) {
        Some(value) => value,
        None => before,
    }
}

/// One `Scene.Update` frame as the file capture records it. Physics off
/// skips simulate and leaves the ray and the pose. An enabled frame drains
/// the ray because that scene's simulate does, and advances the pose.
/// Objects and presences still run when they are scheduled.
pub fn interval_frame(
    physics_enabled: bool,
    pending_rays: u32,
    pose: u32,
    object_scheduled: bool,
    presence_present: bool,
) -> Interval {
    let (simulate_calls, physics_steps, pending_rays, pose) = if physics_enabled {
        (1, 1, 0, pose.saturating_add(1))
    } else {
        (0, 0, pending_rays, pose)
    };
    Interval {
        scene_frame: 1,
        simulate_calls,
        physics_steps,
        object_updates: u32::from(object_scheduled),
        presence_updates: u32::from(presence_present),
        pending_rays,
        pose,
    }
}

/// The pinned interval document. The inputs are the capture's cases.
pub fn physics_enabled_text() -> String {
    let mut text = String::from(
        "format 1\nsimulated false\nnative unloaded\ninitialise not_called\nreenable called\n",
    );
    let stored_disable = true;
    let (after_constructor, after_loaded) = startup_override(stored_disable, true);
    text.push_str("case startup-stored-off\n");
    line(&mut text, "stored_disable", word(stored_disable));
    line(&mut text, "after_constructor", word(after_constructor));
    line(&mut text, "after_region_loaded", word(after_loaded));
    // RegionLoaded sets the live flag and leaves the stored flag.
    line(&mut text, "stored_disable_after", word(stored_disable));
    text.push_str("initialise not_called\n");

    let disable_scripts = false;
    // The constructor writes m_scripts_enabled from !DisableScripts. The setter is not used.
    let scripts_at_start = !disable_scripts;
    text.push_str("case estate-without-commands\n");
    line(&mut text, "physics_before", word(true));
    text.push_str("commands absent\n");
    text.push_str("disable_physics true\n");
    line(
        &mut text,
        "physics_after",
        word(estate_physics(true, false, true)),
    );
    line(&mut text, "stored_disable", word(true));
    line(
        &mut text,
        "scripts_enabled",
        word(estate_scripts(scripts_at_start, disable_scripts)),
    );
    line(&mut text, "scripts_before", word(scripts_at_start));

    let physics_after = estate_physics(true, true, true);
    text.push_str("case estate-with-commands\n");
    line(&mut text, "physics_before", word(true));
    text.push_str("commands present\n");
    text.push_str("disable_physics true\n");
    line(&mut text, "physics_after", word(physics_after));
    line(&mut text, "stored_disable", word(true));
    line(
        &mut text,
        "scripts_enabled",
        word(estate_scripts(scripts_at_start, disable_scripts)),
    );

    let rays_before = 1;
    let pose_before = 3;
    let off = interval_frame(physics_after, rays_before, pose_before, true, true);
    text.push_str("case frame-off\n");
    text.push_str("trigger estate-with-commands\n");
    line(&mut text, "physics_enabled", word(physics_after));
    push_interval(&mut text, &off, true, rays_before, pose_before);

    push_console(&mut text, "console-false", true, "false");
    push_console(&mut text, "console-bad", true, "nope");
    // `bool.TryParse` trims NUL. The scene starts enabled.
    push_console(&mut text, "console-nul-false", true, "\0false\0");

    let on = interval_frame(true, rays_before, pose_before, true, true);
    text.push_str("case frame-on\n");
    text.push_str("trigger none\n");
    line(&mut text, "physics_enabled", word(true));
    push_interval(&mut text, &on, false, rays_before, pose_before);

    push_reenable(&mut text, "estate-reenable", "estate", "commands present\n");
    push_reenable(&mut text, "console-reenable", "console", "token True\n");
    text
}

/// The off interval holds the ray and the pose. The following enabled frame
/// is scene frame 2 and drains that ray.
fn push_reenable(text: &mut String, name: &str, trigger: &str, extra: &str) {
    let off = interval_frame(false, 1, 3, true, true);
    let on = interval_frame(true, off.pending_rays, off.pose, true, true);
    text.push_str("case ");
    text.push_str(name);
    text.push('\n');
    text.push_str("trigger ");
    text.push_str(trigger);
    text.push('\n');
    text.push_str(extra);
    line(text, "physics_enabled", word(true));
    line(text, "rays_held", &off.pending_rays.to_string());
    line(text, "pose_held", &off.pose.to_string());
    line(text, "scene_frame", "2");
    line(text, "simulate_calls", &on.simulate_calls.to_string());
    line(text, "physics_steps", &on.physics_steps.to_string());
    // The capture's object group is visited on the disabled frame only.
    // The presence stays in the map and is visited again on the simulate.
    line(text, "object_updates", "1");
    line(text, "presence_updates", "2");
    line(text, "pending_rays", &on.pending_rays.to_string());
    line(text, "pose", &on.pose.to_string());
}

fn push_console(text: &mut String, name: &str, before: bool, token: &str) {
    text.push_str("case ");
    text.push_str(name);
    text.push('\n');
    line(text, "physics_before", word(before));
    line(text, "token", token);
    match parse_bool(token) {
        Some(value) => {
            line(text, "parsed", word(true));
            line(text, "parsed_value", word(value));
        }
        None => line(text, "parsed", word(false)),
    }
    line(text, "physics_after", word(console_physics(before, token)));
}

fn push_interval(text: &mut String, interval: &Interval, with_before: bool, rays: u32, pose: u32) {
    line(text, "scene_frame", &interval.scene_frame.to_string());
    line(text, "simulate_calls", &interval.simulate_calls.to_string());
    line(text, "physics_steps", &interval.physics_steps.to_string());
    line(text, "object_updates", &interval.object_updates.to_string());
    line(
        text,
        "presence_updates",
        &interval.presence_updates.to_string(),
    );
    line(text, "pending_rays", &interval.pending_rays.to_string());
    line(text, "pose", &interval.pose.to_string());
    if with_before {
        line(text, "rays_before", &rays.to_string());
        line(text, "pose_before", &pose.to_string());
    }
}

fn line(text: &mut String, key: &str, value: &str) {
    text.push_str(key);
    text.push(' ');
    text.push_str(value);
    text.push('\n');
}

fn word(value: bool) -> &'static str {
    if value { "true" } else { "false" }
}

/// `bool.TryParse`: trim whitespace and NUL from both ends, then an ordinal
/// case-insensitive `true` or `false`. An internal NUL does not parse.
fn parse_bool(token: &str) -> Option<bool> {
    let token = token.trim_matches(|ch: char| ch.is_whitespace() || ch == '\0');
    if token.eq_ignore_ascii_case("true") {
        Some(true)
    } else if token.eq_ignore_ascii_case("false") {
        Some(false)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::physics_enabled_text;
    use sha2::{Digest, Sha256};

    #[test]
    fn physics_enabled_interval_matches_the_pinned_scene() {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/jolt-file/physics-enabled/interval.txt");
        let fixture = std::fs::read_to_string(path).expect("interval");
        let rest = fixture.strip_suffix('\n').expect("trailing newline");
        let (left, digest) = rest.rsplit_once("\ndigest ").expect("digest");
        let payload = format!("{left}\n");
        assert_eq!(payload, physics_enabled_text());
        assert_eq!(digest, hex(&Sha256::digest(payload.as_bytes())));
        assert!(payload.contains("reenable called\n"));
        assert!(payload.contains(
            "case estate-reenable\ntrigger estate\ncommands present\nphysics_enabled true\nrays_held 1\npose_held 3\nscene_frame 2\nsimulate_calls 1\nphysics_steps 1\nobject_updates 1\npresence_updates 2\npending_rays 0\npose 4\n"
        ));
        assert!(payload.contains(
            "case console-reenable\ntrigger console\ntoken True\nphysics_enabled true\nrays_held 1\npose_held 3\nscene_frame 2\nsimulate_calls 1\nphysics_steps 1\nobject_updates 1\npresence_updates 2\npending_rays 0\npose 4\n"
        ));
        assert!(payload.contains("after_constructor false\n"));
        assert!(payload.contains("after_region_loaded true\n"));
        assert!(payload.contains("stored_disable_after true\n"));
        assert!(payload.contains(
            "case frame-off\ntrigger estate-with-commands\nphysics_enabled false\nscene_frame 1\nsimulate_calls 0\nphysics_steps 0\nobject_updates 1\npresence_updates 1\npending_rays 1\npose 3\n"
        ));
        assert!(payload.contains(
            "case frame-on\ntrigger none\nphysics_enabled true\nscene_frame 1\nsimulate_calls 1\nphysics_steps 1\nobject_updates 1\npresence_updates 1\npending_rays 0\npose 4\n"
        ));
        let off = super::interval_frame(false, 1, 3, true, true);
        assert_eq!(off.simulate_calls, 0);
        assert_eq!(off.physics_steps, 0);
        assert_eq!(off.pending_rays, 1);
        assert_eq!(off.pose, 3);
        assert_eq!(super::startup_override(true, true), (false, true));
        assert!(super::estate_physics(true, false, true));
        assert!(!super::estate_physics(true, true, true));
        assert!(!super::console_physics(true, "false"));
        assert!(super::console_physics(true, "nope"));
        assert!(payload.contains("case console-nul-false\n"));
        assert!(payload.contains("token \u{0}false\u{0}\n"));
        assert!(!super::console_physics(true, "\0false\0"));
        assert!(super::console_physics(false, "\0True\0"));
        assert!(super::console_physics(true, "fa\0lse"));
        assert!(super::console_physics(true, "no"));
        assert!(super::console_physics(true, "0"));
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().fold(String::new(), |mut text, byte| {
            text.push_str(&format!("{byte:02X}"));
            text
        })
    }
}

// Copyright (c) 2026 Legion Builds
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.PhysicsModules.Jolt/JoltScene.cs
//   Source/OpenSim.Region.PhysicsModules.Jolt.Backend/IPhysicsBackend.cs
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4.
// This port remains available under MPL-2.0 and forms part of Ferroan's
// MIT-licensed work.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors.
// SPDX-License-Identifier: MPL-2.0

//! `jolt sensortest` — the avatar query marker diagnostic.
//!
//! `SensorTest` (`JoltScene.cs` 963–994) checks the avatar's physics query
//! marker: the first root presence (`FirstRootAvatar`, 911–917, ported as
//! [`first_root_avatar`] over the order `Scene.GetScenePresences` yields),
//! the two `OverlapSphere` queries with the `Avatar` filter — one at the
//! avatar and one 100 m away (973, 978) — each hit's identity through
//! `TryGetBodyState`'s user data (976, 981), and the seated state
//! (`IsSatOnObject`, 983). The dispatch lines are the shared ones
//! (665–687): the missing-backend line before the stamp, the region stamp
//! at the root prompt. The window is the `new BodyId[32]` of 972; Pin9
//! truncates at the span silently (`CollectUniqueBodies`,
//! `JoltPhysicsBackend.cs` 4894–4910) and Ferroan keeps the same console
//! text and reports each dropped hit as `physics.sensor-query-hits`
//! (P0.13a). No wall-clock field is in the text, so none is masked. No
//! command is added to the Ferroan console; the native overlap query that
//! fills the window and the console wiring are later rows (P3.13a2,
//! P3.3h).

use ferroan_diag::{Kind, PHYSICS_SENSOR_QUERY_HITS, drop_bound};

use crate::console_cmds::SCENE;

/// `QueryFilter.Avatar` (`IPhysicsBackend.cs` 223): the agent layer both
/// queries ask for, and the layer the query marker lives on.
pub const AVATAR_QUERY_FILTER: u32 = 1 << 3;

/// The sphere radius both queries use (`JoltScene.cs` 973 and 978).
pub const QUERY_RADIUS: f32 = 5.0;

/// The far query's offset (`JoltScene.cs` 978): +100 m on X and Y.
pub const FAR_OFFSET: f32 = 100.0;

/// The unique bodies one query's window holds
/// (`JoltScene.cs` 972, `new BodyId[32]`).
pub const MAX_QUERY_HITS: usize = 32;

/// The avatar the diagnostic addresses: the first root presence
/// (`FirstRootAvatar`, `JoltScene.cs` 911–917). `seated` is
/// `IsSatOnObject`, the `ParentID != 0` of `ScenePresence.cs` 1019.
#[derive(Clone, Debug)]
pub struct SensorAvatar {
    /// `sp.Name` (969).
    pub name: String,
    /// `sp.LocalId` (969): the identity every hit resolves against.
    pub local_id: u32,
    /// `sp.AbsolutePosition` (967): the near query's centre, and the base
    /// of the far query's offset.
    pub position: [f32; 3],
    /// `sp.IsSatOnObject` (983).
    pub seated: bool,
}

/// One scene presence as `FirstRootAvatar` reads it, in the order
/// `Scene.GetScenePresences()` yields (`Scene.cs` 5659, which answers the
/// cached list of `m_scenePresenceMap.Values`, `SceneGraph.cs` 963–985).
/// Only the fields the pin reads here are carried: `IsChildAgent` selects
/// (`ScenePresence.cs` 1001, read at 911–917) and `ParentID` answers
/// `IsSatOnObject` (1006 and 1019). The other three are the fields the
/// handler speaks of the presence it selected (`JoltScene.cs` 967, 969).
#[derive(Clone, Debug)]
pub struct ScenePresence {
    /// `sp.IsChildAgent` (`ScenePresence.cs` 1001): a child agent is not a
    /// root (`JoltScene.cs` 911–917).
    pub is_child: bool,
    /// `sp.ParentID` (`ScenePresence.cs` 1006): non-zero is seated (1019).
    pub parent_id: u32,
    /// `sp.Name` (`JoltScene.cs` 969).
    pub name: String,
    /// `sp.LocalId` (969): the identity every hit resolves against.
    pub local_id: u32,
    /// `sp.AbsolutePosition` (967): the near query's centre, and the base of
    /// the far query's offset.
    pub position: [f32; 3],
}

/// `FirstRootAvatar` (`JoltScene.cs` 911–917): the first presence that is
/// not a child agent, in the order the scene yields them. An empty order
/// answers `None`, which is also what a null scene answers: the pin returns
/// null before the walk when `_scene` is null (913), and `GetScenePresences`
/// answers an empty list when it throws (`SceneGraph.cs` 979–982).
/// `seated` is `IsSatOnObject`, `ParentID != 0` (`ScenePresence.cs` 1019).
#[must_use]
pub fn first_root_avatar<'a>(
    mut presences: impl Iterator<Item = &'a ScenePresence>,
) -> Option<SensorAvatar> {
    presences
        .find(|presence| !presence.is_child)
        .map(|presence| SensorAvatar {
            name: presence.name.clone(),
            local_id: presence.local_id,
            position: presence.position,
            seated: presence.parent_id != 0,
        })
}

/// One overlap query's result window: `JoltScene.cs` 972 allocates
/// `new BodyId[32]` and `OverlapSphere` writes at most that many unique
/// bodies (`CollectUniqueBodies`, `JoltPhysicsBackend.cs` 4894–4910).
#[derive(Clone, Debug, Default)]
pub struct SensorWindow {
    hits: Vec<u32>,
}

impl SensorWindow {
    /// An empty window.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Stores one unique body hit, as `CollectUniqueBodies` writes the
    /// span. Past [`MAX_QUERY_HITS`] the hit is dropped and the bound
    /// reports through the diagnostics helper
    /// (`physics.sensor-query-hits`): Pin9 truncates at the span silently
    /// and Ferroan keeps the same console text and adds the readout
    /// (P0.13a). Returns whether the hit is stored; a caller that stops at
    /// the first `false` reports one drop per query that crossed the
    /// window.
    pub fn push(&mut self, hit: u32) -> bool {
        if self.hits.len() >= MAX_QUERY_HITS {
            drop_bound(
                PHYSICS_SENSOR_QUERY_HITS,
                Kind::Hard,
                MAX_QUERY_HITS as u64,
                (self.hits.len() + 1) as u64,
                "physics.sensor-test",
            );
            return false;
        }
        self.hits.push(hit);
        true
    }

    /// How many unique bodies the window holds — the count `OverlapSphere`
    /// returns in Pin9 (`JoltScene.cs` 973, 978).
    #[must_use]
    pub fn len(&self) -> usize {
        self.hits.len()
    }

    /// True when the window holds no hit.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.hits.is_empty()
    }

    /// The hit at `index`, as the identity loops read the span
    /// (`JoltScene.cs` 976, 981). `None` past the window keeps a seam that
    /// returns a larger count than it stored from reading out of bounds.
    #[must_use]
    pub fn hit(&self, index: usize) -> Option<u32> {
        self.hits.get(index).copied()
    }
}

/// The two backend reads `SensorTest` makes per query: the overlap query
/// (`OverlapSphere`, `JoltScene.cs` 973 and 978) and the body state the
/// identity check resolves each hit through (`TryGetBodyState`, 976 and
/// 981). The production seam is the physics backend's overlap query; the
/// native character and that query are later rows (P3.13a2, P3.3h).
pub trait AvatarOverlap {
    /// Pushes the unique bodies one `OverlapSphere` found into `window`,
    /// and returns how many the window holds, as `CollectUniqueBodies`
    /// returns the span's fill count (`JoltPhysicsBackend.cs` 4894–4910).
    /// The handler caps every returned count at the hits the window stored,
    /// so a seam that answers a larger count cannot spin the identity loops
    /// past them.
    fn overlap_avatar(
        &mut self,
        center: [f32; 3],
        radius: f32,
        filter: u32,
        window: &mut SensorWindow,
    ) -> usize;

    /// The user data one hit resolves through `TryGetBodyState`
    /// (`JoltScene.cs` 976), `None` when the body state is gone. The other
    /// `BodyState` fields are not read here.
    fn body_user_data(&mut self, hit: u32) -> Option<u32>;
}

/// The near query's centre: the avatar's position (`JoltScene.cs` 973).
#[must_use]
pub fn near_center(position: [f32; 3]) -> [f32; 3] {
    position
}

/// The far query's centre: +100 m on X and Y, the same Z
/// (`JoltScene.cs` 978).
#[must_use]
pub fn far_center(position: [f32; 3]) -> [f32; 3] {
    [
        position[0] + FAR_OFFSET,
        position[1] + FAR_OFFSET,
        position[2],
    ]
}

/// `jolt sensortest` (`JoltScene.cs` 768–772 dispatch, 963–994 handler),
/// over the shared dispatch lines (665–687): the missing-backend line
/// before the stamp, the region stamp at the root prompt, and the missing
/// subject inside the handler. `root_prompt` is
/// `MainConsole.Instance.ConsoleScene is null` (686); a `None` backend is
/// the null the dispatch reads once (674–675); a `None` avatar is what
/// [`first_root_avatar`] answers when no root presence exists (965–966), and
/// the caller selects it from the scene's presences. The dispatch's region
/// refusal (`WrongConsoleScene`, 669–670) belongs to P3.27 and is not
/// modelled here: a console scoped to another region returns before the
/// backend is read, so this handler speaks nothing at all.
///
/// The returned text is the console lines joined with `\n`, without a
/// trailing newline, as the pinned handler speaks them.
pub fn sensor_test(
    region: &str,
    root_prompt: bool,
    backend: Option<&mut dyn AvatarOverlap>,
    avatar: Option<&SensorAvatar>,
) -> String {
    let Some(backend) = backend else {
        return format!("{SCENE} no backend.");
    };
    let mut lines: Vec<String> = Vec::new();
    if root_prompt {
        lines.push(format!("{SCENE} --- region '{region}' ---"));
    }
    let Some(avatar) = avatar else {
        lines.push(format!("{SCENE} no logged-in avatar - log in first."));
        return lines.join("\n");
    };

    // The near query and its identity loop (972–976). The loop does not
    // break: every hit resolves, and the last match stores its user data.
    let mut near = SensorWindow::new();
    let near_count = backend
        .overlap_avatar(
            near_center(avatar.position),
            QUERY_RADIUS,
            AVATAR_QUERY_FILTER,
            &mut near,
        )
        .min(near.len());
    let mut near_found = false;
    let mut near_user_data = 0u32;
    for index in 0..near_count {
        let Some(hit) = near.hit(index) else {
            continue;
        };
        if backend.body_user_data(hit) == Some(avatar.local_id) {
            near_found = true;
            near_user_data = avatar.local_id;
        }
    }

    // The far query (978–981): the same identity, and only whether one hit
    // resolved. The loop does not break either, so every hit resolves.
    let mut far = SensorWindow::new();
    let far_count = backend
        .overlap_avatar(
            far_center(avatar.position),
            QUERY_RADIUS,
            AVATAR_QUERY_FILTER,
            &mut far,
        )
        .min(far.len());
    let mut far_found = false;
    for index in 0..far_count {
        let Some(hit) = far.hit(index) else {
            continue;
        };
        if backend.body_user_data(hit) == Some(avatar.local_id) {
            far_found = true;
        }
    }

    let seated = avatar.seated;
    let verdict = if near_found && !far_found {
        "PASS: the query marker is query-visible LIVE via the physics Avatar filter - avatar found in range, identity by UserData, not found out of range."
    } else if seated {
        "note: avatar is SEATED -> no marker -> physics agent-query can't find it (expected). `jolt unsit` and re-run to see the marker."
    } else {
        "FAIL: the physics agent-query did NOT find the avatar marker in range - the query marker is not query-visible live."
    };
    let resolved = if near_found {
        format!(" (resolved id={near_user_data})")
    } else {
        String::new()
    };
    lines.push(format!(
        "{SCENE} avatar query marker - physics agent-query vs the live avatar '{}' (LocalId={}):",
        avatar.name, avatar.local_id
    ));
    lines.push("  (OpenSim llSensor is scene-graph and does NOT use this; the marker is what makes llCastRay/overlap agent-queries find an avatar.)".to_string());
    lines.push(format!(
        "  NEAR overlap (sphere r=5 at avatar): {near_count} agent-layer hit(s); avatar marker (UserData={}) found = {}{resolved}",
        avatar.local_id,
        yes_no(near_found)
    ));
    lines.push(format!(
        "  FAR  overlap (sphere r=5, +100 m):   {far_count} agent-layer hit(s); avatar marker found = {}",
        yes_no(far_found)
    ));
    lines.push(format!(
        "  avatar seated = {}  (SEATED => the query marker is destroyed with the character, so a PHYSICS agent-query cannot find it; OpenSim's scene-graph llSensor still finds seated avatars.)",
        yes_no(seated)
    ));
    lines.push(format!("  [{verdict}]"));
    lines.push("  llSensor(AGENT) itself: works out-of-box (scene-graph) for WALKING and SEATED avatars - no physics wiring needed. This test validates the marker for the llCastRay/overlap path (see `jolt raytest`).".to_string());
    lines.join("\n")
}

/// `Y` or `N`, the flag spelling the console diagnostics share.
pub(crate) fn yes_no(value: bool) -> &'static str {
    if value { "Y" } else { "N" }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::collections::HashMap;
    use std::path::PathBuf;

    /// The scripted seam the fixture replays: the recorded answers, and the
    /// calls it received in order. Every hit in a script is pushed, so a
    /// query past the window reports its drops as `physics.sensor-query-hits`
    /// where the pin truncates silently.
    struct ScriptedSensor {
        scripts: [Vec<(u32, Option<u32>)>; 2],
        states: HashMap<u32, u32>,
        queries: usize,
        calls: Vec<String>,
    }

    impl ScriptedSensor {
        fn new(near: Vec<(u32, Option<u32>)>, far: Vec<(u32, Option<u32>)>) -> Self {
            let mut states = HashMap::new();
            for (handle, user_data) in near.iter().chain(far.iter()) {
                if let Some(user_data) = user_data {
                    states.insert(*handle, *user_data);
                }
            }
            Self {
                scripts: [near, far],
                states,
                queries: 0,
                calls: Vec::new(),
            }
        }
    }

    impl AvatarOverlap for ScriptedSensor {
        fn overlap_avatar(
            &mut self,
            center: [f32; 3],
            radius: f32,
            filter: u32,
            window: &mut SensorWindow,
        ) -> usize {
            self.calls.push(format!(
                "overlap {} {} {} {} {} {}",
                hex(center[0]),
                hex(center[1]),
                hex(center[2]),
                hex(radius),
                filter,
                MAX_QUERY_HITS
            ));
            let script = self
                .scripts
                .get(self.queries)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            self.queries += 1;
            for (handle, user_data) in script {
                if let Some(user_data) = user_data {
                    self.states.insert(*handle, *user_data);
                }
                window.push(*handle);
            }
            window.len()
        }

        fn body_user_data(&mut self, hit: u32) -> Option<u32> {
            let user_data = self.states.get(&hit).copied();
            self.calls.push(format!(
                "resolve {} -> {}",
                hit,
                user_data
                    .map(|resolved| format!("{resolved:08X}"))
                    .unwrap_or_else(|| "gone".to_string())
            ));
            user_data
        }
    }

    struct CaseRecord {
        console: String,
        scene: String,
        /// The scene's presences, in the order the pin walked them.
        avatars: Vec<ScenePresence>,
        /// `None` is the missing backend; `Some` is the scripted one.
        backend: Option<BackendRecord>,
    }

    struct BackendRecord {
        near: Vec<(u32, Option<u32>)>,
        far: Vec<(u32, Option<u32>)>,
        calls: Vec<String>,
    }

    #[test]
    fn sensor_fixture_matches_the_pinned_handler() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/jolt-file");
        let manifest = std::fs::read_to_string(root.join("manifest.txt")).expect("manifest");
        assert!(manifest.lines().any(|line| line == "sensor"));
        let result = std::fs::read_to_string(root.join("sensor/result.txt")).expect("result");
        let calls = std::fs::read_to_string(root.join("sensor/calls.txt")).expect("calls");

        // The payload is everything before the digest line, and the digest is
        // its SHA-256, as `ConsoleOracle.Format` and the file oracle write it.
        let rest = result.strip_suffix('\n').expect("trailing newline");
        let (left, digest) = rest.rsplit_once("\ndigest ").expect("digest");
        let payload = format!("{left}\n");
        let computed =
            Sha256::digest(payload.as_bytes())
                .iter()
                .fold(String::new(), |mut text, byte| {
                    text.push_str(&format!("{byte:02X}"));
                    text
                });
        assert_eq!(digest, computed, "digest");
        assert!(payload.starts_with(
            "format 1\nsource JoltScene.cs 963-994\ndispatch JoltScene.cs 665-687\nmarker JoltScene.cs 911-917\nwindow 32\nfilter Avatar\nradius 5\nnative not_called\nclock none\n"
        ));
        assert_eq!(
            line_value(&payload, "window ").expect("window"),
            MAX_QUERY_HITS.to_string()
        );

        let records = parse_calls(&calls);
        let bodies = parse_cases(&payload);
        assert_eq!(bodies.len(), records.len(), "one record per case");
        assert!(!bodies.is_empty());
        // The header's `clock none` is the oracle's claim about its own capture,
        // so the claim is tested on the recorded text: this project masks a
        // wall-clock or a process field as `#` (the console fixture's RSS and
        // thread counts are), and no recorded case body carries one. The replay
        // below is what makes the row's closure hold rather than this line — the
        // handler here has no clock to read and still reproduces every recorded
        // line byte for byte, and the oracle compares two reads of the capture,
        // so a clock that moves fails the capture before it reaches this file.
        assert!(
            !bodies.iter().any(|(_, body)| body.contains('#')),
            "a recorded case body carries a masked field"
        );
        let mut replayed = 0;
        for (name, body) in &bodies {
            let record = &records
                .iter()
                .find(|(recorded, _)| recorded == name)
                .unwrap_or_else(|| panic!("no call record for case {name}"))
                .1;
            let root_prompt = record.console == "root";
            assert!(root_prompt || record.console == "region", "{name}: scope");
            // The selection is the ported `FirstRootAvatar` (911-917) over the
            // presences the pin walked, not a rule the test writes itself: the
            // `child-first` case records a child ahead of a root, so a wrong
            // rule replays the wrong subject and the text below differs.
            let avatar = first_root_avatar(record.avatars.iter());
            let walked = record.avatars.len();
            match (record.scene.as_str(), walked) {
                ("empty" | "null", 0) => {}
                ("present", count) if count > 0 => {}
                (scene, count) => {
                    panic!("{name}: scene {scene:?} with {count} presence records")
                }
            }
            let mut scripted = record
                .backend
                .as_ref()
                .map(|backend| ScriptedSensor::new(backend.near.clone(), backend.far.clone()));
            let text = match scripted.as_mut() {
                Some(seam) => sensor_test("North", root_prompt, Some(seam), avatar.as_ref()),
                None => sensor_test("North", root_prompt, None, avatar.as_ref()),
            };
            assert_eq!(&text, body, "case {name}");
            if let (Some(seam), Some(backend)) = (&scripted, &record.backend) {
                assert_eq!(seam.calls, backend.calls, "case {name} backend calls");
            }
            replayed += 1;
        }
        assert_eq!(replayed, 12, "every recorded case replays");

        // The window bound reports where Pin9 truncates silently. Only the
        // over-window case crosses it, so the id names that case's drops.
        let report = ferroan_diag::render();
        assert!(
            report.contains(
                "limit physics.sensor-query-hits hard drop configured=32 observed=33 route=physics.sensor-test"
            ),
            "{report}"
        );
        let metrics = ferroan_diag::metrics();
        assert!(
            metrics.contains(
                "ferroan_limit_hits_total{limit=\"physics.sensor-query-hits\",action=\"drop\"}"
            ),
            "{metrics}"
        );
    }

    /// `FirstRootAvatar` (911–917) walks the scene's presences and takes the
    /// first that is not a child agent, and `seated` is `IsSatOnObject`,
    /// `ParentID != 0` (`ScenePresence.cs` 1019). The recorded `child-first`
    /// case feeds this rule the presences the pin walked; this pins the rule
    /// on its own, so a selection that ignores the child flag, or reads the
    /// parent id as something other than the seat, fails here as well.
    #[test]
    fn the_first_root_avatar_skips_a_leading_child() {
        let child = ScenePresence {
            is_child: true,
            parent_id: 0,
            name: "SensorChild".to_string(),
            local_id: 9,
            position: [64.25, 32.5, 12.0],
        };
        let root = ScenePresence {
            is_child: false,
            parent_id: 0,
            name: "SensorWalk".to_string(),
            local_id: 7,
            position: [128.5, 256.25, 30.0],
        };
        let seated = ScenePresence {
            is_child: false,
            parent_id: 42,
            name: "SensorSit".to_string(),
            local_id: 11,
            position: [1.0, 2.0, 3.0],
        };

        assert!(
            first_root_avatar(std::iter::empty()).is_none(),
            "an empty scene has no root"
        );
        assert!(
            first_root_avatar([child.clone()].iter()).is_none(),
            "a child-only scene has no root"
        );
        let selected = first_root_avatar([child.clone(), root.clone(), seated.clone()].iter())
            .expect("the root after the child");
        assert_eq!(selected.name, "SensorWalk", "the child is not the subject");
        assert_eq!(selected.local_id, 7);
        assert_eq!(selected.position, [128.5, 256.25, 30.0]);
        assert!(!selected.seated, "ParentID 0 is not a seat");
        let first =
            first_root_avatar([root.clone(), seated.clone()].iter()).expect("the first root");
        assert!(!first.seated, "the walk stops at the first root");
        assert_eq!(first.local_id, 7);
        assert!(
            first_root_avatar([seated.clone()].iter())
                .expect("the seated root")
                .seated,
            "ParentID 42 is IsSatOnObject"
        );
    }

    /// A seam that answers a larger count than it stored cannot spin the
    /// identity loops past the stored hits: the handler caps both counts at
    /// the hits the window stored, the text reports the capped counts, and
    /// only the stored hits resolve.
    #[test]
    fn the_identity_loops_stop_at_the_stored_hits() {
        struct LyingSensor;
        impl AvatarOverlap for LyingSensor {
            fn overlap_avatar(
                &mut self,
                _center: [f32; 3],
                _radius: f32,
                _filter: u32,
                window: &mut SensorWindow,
            ) -> usize {
                window.push(101);
                window.push(103);
                window.len() + 8
            }

            fn body_user_data(&mut self, hit: u32) -> Option<u32> {
                (hit == 103).then_some(7)
            }
        }
        let avatar = SensorAvatar {
            name: "SensorWalk".to_string(),
            local_id: 7,
            position: [0.0, 0.0, 0.0],
            seated: false,
        };
        let text = sensor_test("North", false, Some(&mut LyingSensor), Some(&avatar));
        assert!(
            text.contains("NEAR overlap (sphere r=5 at avatar): 2 agent-layer hit(s)"),
            "{text}"
        );
        assert!(
            text.contains("FAR  overlap (sphere r=5, +100 m):   2 agent-layer hit(s)"),
            "{text}"
        );
        assert!(text.contains("(resolved id=7)"), "{text}");
    }

    /// The `case NAME LEN` blocks of the result payload, byte-exact.
    fn parse_cases(payload: &str) -> Vec<(String, String)> {
        let bytes = payload.as_bytes();
        let mut cases = Vec::new();
        let mut index = 0;
        while index < bytes.len() {
            let line_end = bytes[index..]
                .iter()
                .position(|byte| *byte == b'\n')
                .map(|offset| index + offset)
                .unwrap_or(bytes.len());
            let line = &payload[index..line_end];
            index = line_end + 1;
            let Some(rest) = line.strip_prefix("case ") else {
                continue;
            };
            let (name, length) = rest
                .rsplit_once(' ')
                .unwrap_or_else(|| panic!("case header {line}"));
            let length: usize = length
                .parse()
                .unwrap_or_else(|error| panic!("case length: {error}"));
            let body = payload
                .get(index..index + length)
                .unwrap_or_else(|| panic!("case {name} body past the end"));
            index += length + 1;
            cases.push((name.to_string(), body.to_string()));
        }
        cases
    }

    /// The per-case records of `calls.txt`.
    fn parse_calls(text: &str) -> Vec<(String, CaseRecord)> {
        let mut records: Vec<(String, CaseRecord)> = Vec::new();
        let mut current: Option<(String, CaseRecord)> = None;
        for line in text.lines() {
            if line == "format 1"
                || line.starts_with("source ")
                || line.starts_with("marker ")
                || line.starts_with("dispatch ")
                || line == "window 32"
                || line == "filter Avatar"
            {
                continue;
            }
            if let Some(name) = line.strip_prefix("case ") {
                if let Some(done) = current.take() {
                    records.push(done);
                }
                current = Some((
                    name.to_string(),
                    CaseRecord {
                        console: String::new(),
                        scene: String::new(),
                        avatars: Vec::new(),
                        backend: None,
                    },
                ));
                continue;
            }
            let (_, record) = current.as_mut().expect("a case before its lines");
            if let Some(scope) = line.strip_prefix("console ") {
                record.console = scope.to_string();
            } else if let Some(scene) = line.strip_prefix("scene ") {
                record.scene = scene.to_string();
            } else if line == "backend none" {
                record.backend = None;
            } else if line == "backend scripted" {
                record.backend = Some(BackendRecord {
                    near: Vec::new(),
                    far: Vec::new(),
                    calls: Vec::new(),
                });
            } else if let Some(script) = line.strip_prefix("script near") {
                let backend = record.backend.as_mut().expect("scripts follow the backend");
                backend.near = parse_hits(script);
            } else if let Some(script) = line.strip_prefix("script far") {
                let backend = record.backend.as_mut().expect("scripts follow the backend");
                backend.far = parse_hits(script);
            } else if let Some(call) = line.strip_prefix("call ") {
                let backend = record.backend.as_mut().expect("calls follow the backend");
                backend.calls.push(call.to_string());
            } else if let Some(avatar) = line.strip_prefix("avatar ") {
                if avatar != "none" {
                    record.avatars.push(parse_avatar(avatar));
                }
            } else {
                panic!("unexpected calls line {line:?}");
            }
        }
        if let Some(done) = current {
            records.push(done);
        }
        records
    }

    /// One `avatar` line, in the order the pin walked the scene:
    /// `avatar NAME LOCAL_ID HX HY HZ child FLAG parent ID`.
    fn parse_avatar(text: &str) -> ScenePresence {
        let fields: Vec<&str> = text.split(' ').collect();
        assert_eq!(fields.len(), 9, "avatar {text}");
        assert_eq!(fields[5], "child", "avatar {text}");
        assert_eq!(fields[7], "parent", "avatar {text}");
        ScenePresence {
            is_child: fields[6] == "1",
            parent_id: fields[8].parse().expect("parent"),
            name: fields[0].to_string(),
            local_id: fields[1].parse().expect("local id"),
            position: [bits(fields[2]), bits(fields[3]), bits(fields[4])],
        }
    }

    fn parse_hits(text: &str) -> Vec<(u32, Option<u32>)> {
        text.split(' ')
            .filter(|field| !field.is_empty())
            .map(|field| {
                let (handle, user_data) = field
                    .split_once(':')
                    .unwrap_or_else(|| panic!("hit {field}"));
                (
                    handle.parse().expect("handle"),
                    if user_data == "gone" {
                        None
                    } else {
                        Some(u32::from_str_radix(user_data, 16).expect("user data"))
                    },
                )
            })
            .collect()
    }

    fn line_value<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
        text.lines().find_map(|line| line.strip_prefix(prefix))
    }

    fn bits(text: &str) -> f32 {
        f32::from_bits(u32::from_str_radix(text, 16).expect("float bits"))
    }

    fn hex(value: f32) -> String {
        format!("{:08X}", value.to_bits())
    }
}

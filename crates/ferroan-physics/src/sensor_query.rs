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
//! marker: the first root presence (`FirstRootAvatar`, 911–917), the two
//! `OverlapSphere` queries with the `Avatar` filter — one at the avatar and
//! one 100 m away (973, 978) — each hit's identity through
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
/// `FirstRootAvatar` returns when no root presence exists (965–966).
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

fn yes_no(value: bool) -> &'static str {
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

    #[derive(Debug)]
    struct AvatarRecord {
        name: String,
        local_id: u32,
        position: [f32; 3],
        child: bool,
        parent: u32,
    }

    struct CaseRecord {
        console: String,
        scene: String,
        avatar: Option<AvatarRecord>,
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
        assert!(
            payload.contains("clock none\n"),
            "no wall-clock field is masked"
        );
        assert_eq!(
            line_value(&payload, "window ").expect("window"),
            MAX_QUERY_HITS.to_string()
        );

        let records = parse_calls(&calls);
        let bodies = parse_cases(&payload);
        assert_eq!(bodies.len(), records.len(), "one record per case");
        assert!(!bodies.is_empty());
        let mut replayed = 0;
        for (name, body) in &bodies {
            let record = &records
                .iter()
                .find(|(recorded, _)| recorded == name)
                .unwrap_or_else(|| panic!("no call record for case {name}"))
                .1;
            let root_prompt = record.console == "root";
            assert!(root_prompt || record.console == "region", "{name}: scope");
            // `FirstRootAvatar` (911-917) answers the first non-child
            // presence: the fixture's single presence, or none.
            let avatar = match &record.avatar {
                None => None,
                Some(avatar) if avatar.child => None,
                Some(avatar) => Some(SensorAvatar {
                    name: avatar.name.clone(),
                    local_id: avatar.local_id,
                    position: avatar.position,
                    seated: avatar.parent != 0,
                }),
            };
            match (record.scene.as_str(), &record.avatar) {
                ("empty" | "null", None) => {}
                ("present", Some(_)) => {}
                (scene, avatar) => {
                    panic!("{name}: scene {scene:?} with an avatar record {avatar:?}")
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
        assert_eq!(replayed, 11, "every recorded case replays");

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
                        avatar: None,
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
                    record.avatar = Some(parse_avatar(avatar));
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

    fn parse_avatar(text: &str) -> AvatarRecord {
        // `avatar NAME LOCAL_ID HX HY HZ child FLAG parent ID`
        let fields: Vec<&str> = text.split(' ').collect();
        assert_eq!(fields.len(), 9, "avatar {text}");
        assert_eq!(fields[5], "child", "avatar {text}");
        assert_eq!(fields[7], "parent", "avatar {text}");
        AvatarRecord {
            name: fields[0].to_string(),
            local_id: fields[1].parse().expect("local id"),
            position: [bits(fields[2]), bits(fields[3]), bits(fields[4])],
            child: fields[6] == "1",
            parent: fields[8].parse().expect("parent"),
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

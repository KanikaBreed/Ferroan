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
//   Source/OpenSim.Region.CoreModules/Framework/EntityTransfer/EntityTransferModule.cs
//     (GetObjectDestination, CrossPrimGroupIntoNewRegion)
//   Source/OpenSim.Region.Framework/Scenes/SceneObjectGroup.cs (CrossAsyncCore)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The crossing worker (P2.10b): one task per crossing the frame hands on,
//! as `StartCrossing` runs each on its own thread. It asks the grid for the
//! region beyond the border, posts `CreateObject` there, and tells the frame
//! whether the object was taken. No region, a lookup that fails, a refusal and
//! a failed post all keep the source. The worker owns its crossing tasks in a
//! `JoinSet` and reaps each finished one, so the set holds only crossings in
//! flight; stopping it cancels every crossing still in flight and none
//! outlives it.

use std::sync::Arc;

use ferroan_scene::{CrossInbox, CrossJob, TerrainFrame, to_xml2_in_region};
use tokio::task::JoinHandle;
use uuid::Uuid;

use crate::config::RegionConfig;
use crate::grid::{GridClient, LocatedRegion};
use crate::simulation_client::{ObjectPost, RegionEnd, SimulationClient};

/// `enterDistance` in `GetObjectDestination`.
const ENTER_DISTANCE: f32 = 0.2;
/// `Constants.RegionSize`, for a neighbour that reports a zero size.
const REGION_SIZE: f32 = 256.0;

/// What one crossing needs from the region.
#[derive(Clone)]
pub struct CrossContext {
    pub client: SimulationClient,
    pub grid: GridClient,
    pub scope: Uuid,
    /// `RegionInfo.WorldLocX` and `WorldLocY`, in metres.
    pub world: [u32; 2],
    /// `RegionInfo.RegionHandle`, written into each part's XML.
    pub region_handle: u64,
}

impl CrossContext {
    pub fn new(config: &RegionConfig, client: SimulationClient) -> Self {
        Self {
            client,
            grid: GridClient::new(config),
            scope: config.scope_id,
            world: [
                config.location[0].wrapping_mul(256),
                config.location[1].wrapping_mul(256),
            ],
            region_handle: config.handle(),
        }
    }
}

/// Run every crossing the frame hands on until the worker stops; stopping it
/// cancels the crossings still in flight, and none outlives it.
pub fn spawn(inbox: CrossInbox, frame: Arc<TerrainFrame>, context: CrossContext) -> JoinHandle<()> {
    tokio::spawn(run(inbox, frame, context))
}

async fn run(inbox: CrossInbox, frame: Arc<TerrainFrame>, context: CrossContext) {
    run_with(inbox, frame, context, |_| {}).await
}

/// The worker loop. `reaped` sees the set's size after every reap; the
/// production path ignores it, and the bounded-set test records it to prove
/// the set stays within the crossing bound (Q77).
async fn run_with(
    mut inbox: CrossInbox,
    frame: Arc<TerrainFrame>,
    context: CrossContext,
    mut reaped: impl FnMut(usize),
) {
    let mut crossings = tokio::task::JoinSet::new();
    while let Some(job) = inbox.recv().await {
        let frame = Arc::clone(&frame);
        let context = context.clone();
        crossings.spawn(async move {
            let crossed = cross(&context, &job).await;
            if frame.finish_crossing(job.root, crossed).is_err() {
                tracing::debug!("object crossing: the frame stopped before the answer");
            }
        });
        // A tokio `JoinSet` (1.54.1, task/join_set.rs) keeps every finished
        // task's handle, and with it the task cell sized for the crossing
        // future, until `try_join_next` reaps it. The frame bounds crossings
        // in flight (`region.cross-jobs`), not entries in this set: without
        // the reap the set grows by one per crossing for the region's
        // lifetime. `try_join_next` drains every finished task, so crossings
        // still in flight are untouched.
        while crossings.try_join_next().is_some() {}
        reaped(crossings.len());
    }
    // The inbox closed while this worker still holds the frame alive, so
    // every crossing handed on so far finishes here. Stopping the worker
    // instead drops the `JoinSet`, which cancels the crossings still in
    // flight: none of them outlives `cross_drive` (Q77).
    crossings.join_all().await;
}

/// `GetObjectDestination`, then `CrossPrimGroupIntoNewRegion`'s
/// `CreateObject` (`EntityTransferModule.cs` 2978–2984 at Pin9).
pub async fn cross(context: &CrossContext, job: &CrossJob) -> bool {
    let (x, y) = destination_point(job.target, context.world);
    let found = match context.grid.region_by_position(context.scope, x, y).await {
        Ok(Some(found)) => found,
        Ok(None) => {
            tracing::debug!("object crossing: no region beyond the border; the object stays");
            return false;
        }
        Err(error) => {
            tracing::debug!("object crossing: the grid lookup failed: {error}");
            return false;
        }
    };
    let new_position = entry_position(job.target, context.world, &found);
    let destination = RegionEnd {
        server_uri: found.server_uri,
        region_id: found.region_id,
        name: found.name,
        loc_x: found.loc_x,
        loc_y: found.loc_y,
    };
    let post = ObjectPost {
        xml2: to_xml2_in_region(&job.group, context.region_handle),
        extra: job.group.extra_to_xml_string(),
        modified: job.modified,
        new_position,
        state: String::new(),
    };
    let crossed = context
        .client
        .create_object(&destination, job.root_id, &post)
        .await;
    if !crossed {
        tracing::info!(
            "object crossing: {} refused or did not take {}; it stays",
            destination.name,
            job.root_id
        );
    }
    crossed
}

/// The grid point `GetObjectDestination` asks for: one metre past the
/// border on each axis, from the truncated target. .NET 9 and later saturate
/// the float to int cast and read NaN as 0, as Rust's cast does; the sums
/// wrap as C#'s unchecked ints do.
fn destination_point(target: [f32; 3], world: [u32; 2]) -> (i32, i32) {
    let axis = |value: f32, world: u32| {
        let mut point = (value as i32).wrapping_add(world as i32);
        point = if value >= 0.0 {
            point.wrapping_add(1)
        } else {
            point.wrapping_sub(1)
        };
        point
    };
    (axis(target[0], world[0]), axis(target[1], world[1]))
}

/// `newpos` in `GetObjectDestination`: the target moved into the
/// neighbour's coordinates, kept 0.2 m inside its border. Z is unchanged.
fn entry_position(target: [f32; 3], world: [u32; 2], found: &LocatedRegion) -> [f32; 3] {
    let size = |size: u32| {
        if size == 0 { REGION_SIZE } else { size as f32 }
    };
    let shift = |loc: u32, world: u32| (loc as i32).wrapping_sub(world as i32) as f32;
    let x = target[0] - shift(found.loc_x, world[0]);
    let y = target[1] - shift(found.loc_y, world[1]);
    [
        utils_clamp(x, ENTER_DISTANCE, size(found.size_x) - ENTER_DISTANCE),
        utils_clamp(y, ENTER_DISTANCE, size(found.size_y) - ENTER_DISTANCE),
        target[2],
    ]
}

/// `Utils.Clamp(float, float, float)` (`Util.cs` 644–652 at Pin10): the two
/// comparisons in C# order, so NaN — which compares false against both — is
/// returned unchanged, as it is in C#.
fn utils_clamp(value: f32, min: f32, max: f32) -> f32 {
    if value > max {
        max
    } else if value < min {
        min
    } else {
        value
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    fn neighbour(loc_x: u32, loc_y: u32) -> LocatedRegion {
        LocatedRegion {
            region_id: Uuid::parse_str("c3e1a9b4-6d27-4f80-91ab-5e8c0d2f7a33").unwrap(),
            name: "Ferroan Neighbour".to_string(),
            loc_x,
            loc_y,
            size_x: 256,
            size_y: 256,
            server_uri: "http://127.0.0.1:9000/".to_string(),
            endpoint: "127.0.0.1:9000".parse().unwrap(),
        }
    }

    const HOME: [u32; 2] = [256_000, 256_000];

    #[test]
    fn the_pin8_crossings_ask_for_the_neighbour_and_enter_at_its_edge() {
        // Eastbound: home edit to (264, 128, 40), entry (8, 128, 40).
        assert_eq!(
            destination_point([264.0, 128.0, 40.0], HOME),
            (256_265, 256_129)
        );
        assert_eq!(
            entry_position([264.0, 128.0, 40.0], HOME, &neighbour(256_256, 256_000)),
            [8.0, 128.0, 40.0]
        );
        // Westbound, from the neighbour: (-8, 128, 40) enters home at 248.
        let east = [256_256, 256_000];
        assert_eq!(
            destination_point([-8.0, 128.0, 40.0], east),
            (256_247, 256_129)
        );
        assert_eq!(
            entry_position([-8.0, 128.0, 40.0], east, &neighbour(256_000, 256_000)),
            [248.0, 128.0, 40.0]
        );
    }

    #[test]
    fn the_entry_is_kept_inside_the_neighbour_and_a_zero_size_is_256() {
        let mut found = neighbour(256_256, 256_000);
        assert_eq!(
            entry_position([256.0, 300.0, 5.0], HOME, &found),
            [0.2, 255.8, 5.0]
        );
        found.size_x = 0;
        found.size_y = 512;
        assert_eq!(
            entry_position([1000.0, 300.0, 5.0], HOME, &found),
            [255.8, 300.0, 5.0]
        );
        // A truncated negative fraction still steps one metre west.
        assert_eq!(
            destination_point([-0.5, 0.5, 0.0], HOME),
            (255_999, 256_001)
        );
        // A huge or NaN coordinate saturates or reads 0, and the sum wraps.
        assert_eq!(
            destination_point([f32::MAX, f32::NAN, 0.0], HOME).0,
            i32::MAX.wrapping_add(256_000).wrapping_add(1)
        );
        assert_eq!(
            destination_point([f32::MAX, f32::NAN, 0.0], HOME).1,
            255_999
        );
        // C#'s `Utils.Clamp` compares NaN false against both bounds and so
        // returns it unchanged; a NaN target would stay NaN here too. (A NaN
        // position never starts a crossing: `PositionIsInCurrentRegion` reads
        // it as inside.)
        let nan_entry = entry_position(
            [f32::NAN, f32::NAN, 40.0],
            HOME,
            &neighbour(256_256, 256_000),
        );
        assert!(nan_entry[0].is_nan() && nan_entry[1].is_nan());
    }

    /// One mock grid and object handler. `answer` is the object reply, and
    /// `park` holds that reply for the given duration, so a test can stop the
    /// worker while a `CreateObject` is still in flight.
    async fn mock(
        status: axum::http::StatusCode,
        answer: &'static str,
        found: bool,
        park: std::time::Duration,
    ) -> (String, Arc<Mutex<Vec<(String, String)>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&seen);
        let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", socket.local_addr().unwrap());
        let server_uri = format!("{base}/");
        let app = axum::Router::new().fallback(move |uri: axum::http::Uri, body: String| {
            recorded
                .lock()
                .unwrap()
                .push((uri.path().to_string(), body.clone()));
            let server_uri = server_uri.clone();
            async move {
                if uri.path() == "/grid" {
                    let mut reply = ferroan_http::FieldMap::new();
                    if found {
                        let mut region = ferroan_http::FieldMap::new();
                        for (key, value) in [
                            ("uuid", "c3e1a9b4-6d27-4f80-91ab-5e8c0d2f7a33".to_string()),
                            ("locX", "256256".to_string()),
                            ("locY", "256000".to_string()),
                            ("sizeX", "256".to_string()),
                            ("sizeY", "256".to_string()),
                            ("regionName", "Ferroan Neighbour".to_string()),
                            ("serverIP", "127.0.0.1".to_string()),
                            ("serverPort", "9000".to_string()),
                            ("serverURI", server_uri),
                        ] {
                            region.insert(key.to_owned(), ferroan_http::Field::Str(value));
                        }
                        reply.insert("result".to_owned(), ferroan_http::Field::Map(region));
                    } else {
                        reply.insert(
                            "result".to_owned(),
                            ferroan_http::Field::Str("null".to_owned()),
                        );
                    }
                    let xml = ferroan_http::build_xml_response(&reply).unwrap();
                    return (axum::http::StatusCode::OK, xml);
                }
                tokio::time::sleep(park).await;
                (status, answer.to_string())
            }
        });
        tokio::spawn(async move { axum::serve(socket, app).await.unwrap() });
        (base, seen)
    }

    fn context(base: &str) -> CrossContext {
        CrossContext {
            client: SimulationClient::new().unwrap(),
            grid: GridClient::from_base(base),
            scope: Uuid::nil(),
            world: HOME,
            region_handle: 1_099_511_628_032_000,
        }
    }

    fn job() -> CrossJob {
        let request = include_str!("../../../fixtures/object-cross/eastbound.request.http");
        let body = request.split_once("\r\n\r\n").unwrap().1;
        let fields: serde_json::Value = serde_json::from_str(body).unwrap();
        let group = ferroan_scene::from_xml2(fields["sog"].as_str().unwrap()).unwrap();
        CrossJob {
            root: group.parts[0].local_id,
            root_id: group.parts[0].uuid,
            target: [264.0, 128.0, 40.0],
            group,
            modified: true,
        }
    }

    #[tokio::test]
    async fn a_taken_object_posts_the_pin8_body_and_reports_crossed() {
        let (base, seen) = mock(
            axum::http::StatusCode::OK,
            "True",
            true,
            std::time::Duration::ZERO,
        )
        .await;
        assert!(cross(&context(&base), &job()).await);
        let seen = seen.lock().unwrap().clone();
        assert_eq!(seen.len(), 2);
        assert_eq!(seen[0].0, "/grid");
        assert!(seen[0].1.contains("X=256265"), "{}", seen[0].1);
        assert!(seen[0].1.contains("Y=256129"), "{}", seen[0].1);
        assert_eq!(seen[1].0, format!("/object/{}/", job().root_id));
        let request = include_str!("../../../fixtures/object-cross/eastbound.request.http");
        assert_eq!(seen[1].1, request.split_once("\r\n\r\n").unwrap().1);
    }

    #[tokio::test]
    async fn a_refusal_a_bad_request_or_no_region_keeps_the_object() {
        for (status, answer, found, posts) in [
            (axum::http::StatusCode::OK, "False", true, 2),
            (axum::http::StatusCode::BAD_REQUEST, "", true, 2),
            (axum::http::StatusCode::OK, "True", false, 1),
        ] {
            let (base, seen) = mock(status, answer, found, std::time::Duration::ZERO).await;
            assert!(!cross(&context(&base), &job()).await, "{status} {answer}");
            assert_eq!(seen.lock().unwrap().len(), posts);
        }
    }

    /// Stopping the worker cancels a crossing still in flight: a `CreateObject`
    /// POST parked on the mock's reply must never answer the frame, so the
    /// object stays, nothing is deleted and no storage flush follows (Q77).
    #[tokio::test]
    async fn stopping_the_worker_cancels_a_crossing_still_in_flight() {
        let request = include_str!("../../../fixtures/object-cross/eastbound.request.http");
        let body = request.split_once("\r\n\r\n").unwrap().1;
        let fields: serde_json::Value = serde_json::from_str(body).unwrap();
        let group = ferroan_scene::from_xml2(fields["sog"].as_str().unwrap()).unwrap();
        let frame = Arc::new(
            ferroan_scene::TerrainFrame::with_objects(None, Arc::new(vec![group]), None).unwrap(),
        );
        // Admission re-keys every part with a frame-allocated local id, so the
        // edit has to name the stored root, not the fixture's.
        let stored = frame
            .stored_groups()
            .iter()
            .flat_map(|group| group.parts.iter())
            .find(|part| part.parent_id == 0)
            .expect("stored root")
            .clone();
        let root = stored.local_id;
        let owner = stored.owner_id;
        let mut backups = frame.take_backup_inbox().unwrap();
        let link = ferroan_scene::ViewerLink {
            feed: frame.new_feed(),
            seeds_sent: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            circuit_open: Arc::new(std::sync::atomic::AtomicBool::new(true)),
            look: Arc::new(ferroan_scene::AvatarLook {
                first_name: "Owner".to_owned(),
                last_name: "Resident".to_owned(),
                title: String::new(),
                visual_params: vec![1],
                texture: vec![4],
                height: 1.9,
                hover: 0.0,
            }),
            teleport_flags: 1 << 7,
            rights: ferroan_scene::DeleteRights::default(),
            viewer_god: false,
        };
        frame.attach(owner, link).unwrap().wait().await.unwrap();
        frame
            .post_login(
                owner,
                ferroan_scene::Presence {
                    position: [172.0, 128.0, 35.0],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    velocity: [0.0, 0.0, 0.0],
                    control_flags: 0,
                    draw_distance: 255.0,
                },
                Uuid::nil(),
            )
            .unwrap()
            .wait()
            .await
            .unwrap();
        let (base, seen) = mock(
            axum::http::StatusCode::OK,
            "True",
            true,
            std::time::Duration::from_millis(500),
        )
        .await;
        let worker = spawn(
            frame.cross_inbox().unwrap(),
            Arc::clone(&frame),
            context(&base),
        );
        let mut data = Vec::new();
        for axis in [264.0f32, 128.0, 40.0] {
            data.extend(axis.to_le_bytes());
        }
        frame
            .object_change(
                owner,
                vec![ferroan_scene::PrimEdit {
                    local_id: root,
                    kind: 9,
                    data,
                }],
            )
            .unwrap();
        // The crossing is in flight: the grid answered and the `CreateObject`
        // post reached the mock, which parks before replying.
        let posted = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                if seen
                    .lock()
                    .unwrap()
                    .iter()
                    .any(|(path, _)| path.starts_with("/object/"))
                {
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await;
        assert!(posted.is_ok(), "the crossing never reached the mock");
        worker.abort();
        assert!(worker.await.unwrap_err().is_cancelled());
        // Past the mock's park: a crossing that outlived the worker would
        // answer "True", delete the object and flush storage.
        tokio::time::sleep(std::time::Duration::from_millis(900)).await;
        assert!(
            backups.try_recv().is_err(),
            "a cancelled crossing still deleted the object"
        );
    }

    /// The production worker-to-frame path: a mock answering `True` must make
    /// the frame drop the group and queue its storage delete through the
    /// answer `spawn`/`run` delivers. No other test drives `run`'s
    /// `finish_crossing` call — the frame tests call `finish_crossing`
    /// directly and the `cross` tests stop at the answer — so deleting the
    /// call, or the `crossings.spawn` wiring around it, would leave the suite
    /// green (Q77).
    #[tokio::test]
    async fn a_taken_crossing_answers_the_frame_and_drops_the_group() {
        let request = include_str!("../../../fixtures/object-cross/eastbound.request.http");
        let body = request.split_once("\r\n\r\n").unwrap().1;
        let fields: serde_json::Value = serde_json::from_str(body).unwrap();
        let group = ferroan_scene::from_xml2(fields["sog"].as_str().unwrap()).unwrap();
        let frame = Arc::new(
            ferroan_scene::TerrainFrame::with_objects(None, Arc::new(vec![group]), None).unwrap(),
        );
        // Admission re-keys every part with a frame-allocated local id, so the
        // edit has to name the stored root, not the fixture's.
        let stored = frame
            .stored_groups()
            .iter()
            .flat_map(|group| group.parts.iter())
            .find(|part| part.parent_id == 0)
            .expect("stored root")
            .clone();
        let root = stored.local_id;
        let root_uuid = stored.uuid;
        let owner = stored.owner_id;
        let mut backups = frame.take_backup_inbox().unwrap();
        let feed = frame.new_feed();
        let link = ferroan_scene::ViewerLink {
            feed: Arc::clone(&feed),
            seeds_sent: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            circuit_open: Arc::new(std::sync::atomic::AtomicBool::new(true)),
            look: Arc::new(ferroan_scene::AvatarLook {
                first_name: "Owner".to_owned(),
                last_name: "Resident".to_owned(),
                title: String::new(),
                visual_params: vec![1],
                texture: vec![4],
                height: 1.9,
                hover: 0.0,
            }),
            teleport_flags: 1 << 7,
            rights: ferroan_scene::DeleteRights::default(),
            viewer_god: false,
        };
        frame.attach(owner, link).unwrap().wait().await.unwrap();
        frame
            .post_login(
                owner,
                ferroan_scene::Presence {
                    position: [172.0, 128.0, 35.0],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    velocity: [0.0, 0.0, 0.0],
                    control_flags: 0,
                    draw_distance: 255.0,
                },
                Uuid::nil(),
            )
            .unwrap()
            .wait()
            .await
            .unwrap();
        let (base, seen) = mock(
            axum::http::StatusCode::OK,
            "True",
            true,
            std::time::Duration::ZERO,
        )
        .await;
        let worker = spawn(
            frame.cross_inbox().unwrap(),
            Arc::clone(&frame),
            context(&base),
        );
        let mut data = Vec::new();
        for axis in [264.0f32, 128.0, 40.0] {
            data.extend(axis.to_le_bytes());
        }
        frame
            .object_change(
                owner,
                vec![ferroan_scene::PrimEdit {
                    local_id: root,
                    kind: 9,
                    data,
                }],
            )
            .unwrap();
        // The answer ran: the frame dropped the group and queued the silent
        // `DeleteSceneObject` as a storage batch with nothing to save. The
        // delete is enqueued only after the group is hidden, so seeing the
        // batch proves `end_crossing_left` ran through `run`'s answer.
        let deleted = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                while let Ok(queued) = backups.try_recv() {
                    if !queued.batch.delete.is_empty() {
                        return queued.batch;
                    }
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the frame never queued the storage delete");
        assert!(deleted.save.is_empty());
        assert_eq!(deleted.delete, vec![root_uuid]);
        assert!(
            seen.lock()
                .unwrap()
                .iter()
                .any(|(path, _)| path.starts_with("/object/")),
            "the worker never posted the crossing"
        );
        // The group is gone from the frame: a viewer naming it again — an edit
        // with no data, which the ghost branch answers before anything else —
        // is told to kill it. That kill is the frame-side proof the answer
        // `run` delivered dropped the group. Clearing the transit marks is
        // not observable from this crate (the frame keeps them private); the
        // frame test
        // `a_successful_crossing_deletes_the_linkset_silently_and_from_the_store`
        // covers it.
        frame
            .object_change(
                owner,
                vec![ferroan_scene::PrimEdit {
                    local_id: root,
                    kind: 9,
                    data: Vec::new(),
                }],
            )
            .unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                if feed
                    .take_avatar_packets(64)
                    .into_iter()
                    .any(|packet| {
                        matches!(packet, ferroan_scene::AvatarPacket::Kill(ids) if ids == vec![root])
                    })
                {
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the frame never told the viewer the group was gone");
        worker.abort();
    }

    /// splitmix64, the generator the other fuzz rounds use: seeded once, so
    /// every run replays the same coordinates and a finding names its
    /// iteration.
    struct FuzzRng(u64);

    impl FuzzRng {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        }

        fn below(&mut self, n: usize) -> usize {
            (self.next() % n as u64) as usize
        }

        fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
            &items[self.below(items.len())]
        }
    }

    /// A coordinate the crossing arithmetic must survive: ordinary positions,
    /// the edges of the float range, NaN, both infinities, and the values a
    /// viewer's position update can carry after the cast.
    fn fuzz_coordinate(rng: &mut FuzzRng) -> f32 {
        match rng.below(8) {
            0 => *rng.pick(&[0.0, -0.0, 0.2, -0.2, 255.8, 256.0, -256.0]),
            1 => *rng.pick(&[
                f32::MAX,
                f32::MIN,
                f32::NAN,
                f32::INFINITY,
                f32::NEG_INFINITY,
            ]),
            2 => f32::from_bits(rng.next() as u32),
            3 => (rng.next() % 512) as f32 - 256.0,
            4 => (rng.next() % 1000) as f32 / 8.0,
            5 => f32::from_bits(1) * (rng.next() % 100) as f32,
            6 => 1.0e-45 * (rng.next() % 1000) as f32,
            _ => *rng.pick(&[0.0, 0.2, -0.2, 255.8, 256.0]),
        }
    }

    /// Seeded fuzz (Q579): the crossing arithmetic under random coordinates
    /// and a random neighbour. The target is a viewer position (outside
    /// bytes once the frame carries it), the neighbour is a grid reply, and
    /// `destination_point` and `entry_position` feed both to a grid lookup
    /// and a `CreateObject` post. None of them may panic: the casts saturate
    /// as .NET's do, the sums wrap as C#'s unchecked ints do, and the port's
    /// clamp answers NaN unchanged. The shipped `Utils.Clamp` answers `max`
    /// for NaN instead: `EntityTransferModule.cs` 2953–2954 calls it under
    /// `using OpenMetaverse`, so the binding is libopenmetaverse's
    /// `OpenMetaverse.Types/Utils.cs` 87–90 at `a3596616`,
    /// `(value < max) ? (value > min ? value : min) : max` — not OpenSim's
    /// own generic `Util.Clamp<T>` (`Source/OpenSim.Framework/Util.cs`
    /// 644–652), which that path does not call. The divergence sits in
    /// Q77's production `utils_clamp`, which this item does not change, and
    /// a follow-up row owns it. The entry point stays inside the
    /// neighbour's border, or is NaN, on every input.
    #[test]
    fn the_crossing_arithmetic_holds_on_fuzzed_coordinates() {
        let mut rng = FuzzRng(0x0579_0000_0000_0007);
        for iteration in 0..20_000usize {
            let target = [
                fuzz_coordinate(&mut rng),
                fuzz_coordinate(&mut rng),
                fuzz_coordinate(&mut rng),
            ];
            let world = [
                (rng.next() % (1u64 << 20)) as u32 * 256,
                (rng.next() % (1u64 << 20)) as u32 * 256,
            ];
            let found = LocatedRegion {
                region_id: Uuid::from_u128(iteration as u128 + 1),
                name: String::new(),
                loc_x: rng.next() as u32,
                loc_y: rng.next() as u32,
                size_x: if rng.below(16) == 0 {
                    0
                } else {
                    rng.next() as u32 % 513
                },
                size_y: if rng.below(16) == 0 {
                    0
                } else {
                    rng.next() as u32 % 513
                },
                server_uri: String::new(),
                endpoint: "127.0.0.1:9000".parse().unwrap(),
            };
            let _ = destination_point(target, world);
            let entry = entry_position(target, world, &found);
            for (axis, size) in [(entry[0], found.size_x), (entry[1], found.size_y)] {
                let border = if size == 0 { REGION_SIZE } else { size as f32 };
                let max = border - ENTER_DISTANCE;
                assert!(
                    axis.is_nan() || (ENTER_DISTANCE..=max).contains(&axis),
                    "iteration {iteration}: entry {axis:?} left the border \
                     {ENTER_DISTANCE}..{max} (target {target:?}, size {size})"
                );
            }
            assert!(
                entry[2] == target[2] || (entry[2].is_nan() && target[2].is_nan()),
                "iteration {iteration}: Z moved from {target:?} to {entry:?}"
            );
            // The clamp itself, on random triples: the port answers NaN
            // unchanged and only NaN, and a value lands inside ordered
            // bounds, where the shipped `Utils.Clamp` answers the same. For
            // NaN the shipped clamp answers `max` — the divergence the test
            // doc above names — so these assertions pin the port, not the
            // pin. Unordered bounds check only the NaN equivalence: at a
            // value equal to `max` there the port answers `min` and the
            // shipped clamp answers `max`, and no assertion covers it.
            let value = fuzz_coordinate(&mut rng);
            let min = fuzz_coordinate(&mut rng);
            let max = fuzz_coordinate(&mut rng);
            let clamped = utils_clamp(value, min, max);
            assert_eq!(
                clamped.is_nan(),
                value.is_nan(),
                "iteration {iteration}: clamp {value:?} into {min:?}..{max:?} \
                 answered {clamped:?}"
            );
            if !clamped.is_nan() && min <= max {
                assert!(
                    min <= clamped && clamped <= max,
                    "iteration {iteration}: clamp {value:?} into {min:?}..{max:?} \
                     answered {clamped:?}"
                );
            }
        }
    }

    /// The worker reaps each finished crossing, so its set stays bounded over
    /// the region's lifetime (AGENTS.md §6): tokio's `JoinSet` keeps every
    /// finished task's handle and task cell until reaped, and the frame's
    /// 16-crossing bound limits crossings in flight, not entries in the set.
    /// The test drives 40 refused crossings — `CROSS_JOBS + 24` — through the
    /// production loop in turn: with no region beyond the border the frame
    /// keeps each group clamped inside the border, so one group can cross
    /// again and again. The `run_with` hook records the set's size after every
    /// spawn and reap; removing the reap leaves all 40 finished tasks in the
    /// set and fails the bound. `spawn` returns an `AbortHandle`, so the test
    /// cannot await the crossings, and a test-owned set would reap in the
    /// production loop's place — hence the hook (Q77).
    #[tokio::test]
    async fn the_worker_reaps_finished_crossings_so_the_set_stays_bounded() {
        let request = include_str!("../../../fixtures/object-cross/eastbound.request.http");
        let body = request.split_once("\r\n\r\n").unwrap().1;
        let fields: serde_json::Value = serde_json::from_str(body).unwrap();
        let group = ferroan_scene::from_xml2(fields["sog"].as_str().unwrap()).unwrap();
        let frame = Arc::new(
            ferroan_scene::TerrainFrame::with_objects(None, Arc::new(vec![group]), None).unwrap(),
        );
        // Admission re-keys every part with a frame-allocated local id, so the
        // edit has to name the stored parts, not the fixture's.
        let stored = frame
            .stored_groups()
            .iter()
            .flat_map(|group| group.parts.iter())
            .find(|part| part.parent_id == 0)
            .expect("stored root")
            .clone();
        let root = stored.local_id;
        let owner = stored.owner_id;
        let child = frame
            .stored_groups()
            .iter()
            .flat_map(|group| group.parts.iter())
            .find(|part| part.parent_id != 0)
            .expect("stored child")
            .local_id;
        let feed = frame.new_feed();
        let link = ferroan_scene::ViewerLink {
            feed: Arc::clone(&feed),
            seeds_sent: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            circuit_open: Arc::new(std::sync::atomic::AtomicBool::new(true)),
            look: Arc::new(ferroan_scene::AvatarLook {
                first_name: "Owner".to_owned(),
                last_name: "Resident".to_owned(),
                title: String::new(),
                visual_params: vec![1],
                texture: vec![4],
                height: 1.9,
                hover: 0.0,
            }),
            teleport_flags: 1 << 7,
            rights: ferroan_scene::DeleteRights::default(),
            viewer_god: false,
        };
        frame.attach(owner, link).unwrap().wait().await.unwrap();
        frame
            .post_login(
                owner,
                ferroan_scene::Presence {
                    position: [172.0, 128.0, 35.0],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    velocity: [0.0, 0.0, 0.0],
                    control_flags: 0,
                    draw_distance: 255.0,
                },
                Uuid::nil(),
            )
            .unwrap()
            .wait()
            .await
            .unwrap();
        // No region beyond the border: every crossing is refused at the grid
        // lookup, before any POST, and the frame keeps the group.
        let (base, _seen) = mock(
            axum::http::StatusCode::OK,
            "True",
            false,
            std::time::Duration::ZERO,
        )
        .await;
        let lens = Arc::new(Mutex::new(Vec::new()));
        let worker = {
            let lens = Arc::clone(&lens);
            tokio::spawn(run_with(
                frame.cross_inbox().unwrap(),
                Arc::clone(&frame),
                context(&base),
                move |len: usize| lens.lock().unwrap().push(len),
            ))
        };
        let mut data = Vec::new();
        for axis in [264.0f32, 128.0, 40.0] {
            data.extend(axis.to_le_bytes());
        }
        let crossings = ferroan_scene::CROSS_JOBS + 24;
        for _ in 0..crossings {
            // Drop whatever the previous keep offered, so the wait below only
            // sees this crossing's updates.
            while feed.take_update().is_some() {}
            frame
                .object_change(
                    owner,
                    vec![ferroan_scene::PrimEdit {
                        local_id: root,
                        kind: 9,
                        data: data.clone(),
                    }],
                )
                .unwrap();
            // The kept linkset's full update proves `finish_crossing` ran: the
            // frame frees the crossing's slot before `keep_after_crossing`
            // offers the group again, so the next edit can start a crossing.
            tokio::time::timeout(std::time::Duration::from_secs(5), async {
                loop {
                    if let Some(ferroan_scene::terse::ViewerUpdate::Full { part, .. }) =
                        feed.take_update()
                        && (part.local_id == root || part.local_id == child)
                    {
                        return;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                }
            })
            .await
            .expect("the kept crossing never reached the viewer");
        }
        worker.abort();
        let lens = lens.lock().unwrap();
        assert_eq!(lens.len(), crossings, "an edit never reached the worker");
        assert!(
            lens.iter().copied().max().unwrap() <= ferroan_scene::CROSS_JOBS,
            "the crossing set grew past the bound: {lens:?}"
        );
    }
}

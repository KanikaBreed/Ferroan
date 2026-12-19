// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The frame loop itself: the thread's `run`, the tick it drives, the
//! wake it waits for, and the two physics hand-offs it makes.
//!
//! Q795b moved these out of `crate::frame` and edited no body, so a
//! feature that edits one of them lands here and not in `frame.rs`,
//! and a merge that changes one of them lands here too. The split
//! command runs only against an unsplit `frame.rs`: once the move
//! has landed, main's `frame.rs` declares this module and the command
//! refuses it, so a later round resolves in the child modules, or
//! restores the `frame.rs` from before the declarations landed and
//! re-runs `split all`. Every item is
//! `pub(super)`, which is the visibility a private item of
//! `crate::frame` had before the move: the frame module and its
//! descendants, and no one else. The measurement behind the split and
//! the rest of the map are in
//! [docs/found/Q795.md](../../../../docs/found/Q795.md).

use super::scene_state::FrameBridge;
use super::*;

/// The next tick is one frame after the last one was due, as `Scene.Update`
/// sleeps for what is left of `FrameTime`. A tick that started more than a
/// frame late runs the next one at once and does not try to catch up further.
pub(super) fn next_tick(due: Instant, started: Instant) -> Instant {
    let next = due + frame_wait();
    if next < started { started } else { next }
}

/// `AddPrimShape` and `RemovePrim` for the restored and rezzed groups that
/// changed since the last call, or for every live group when `all` is set.
/// The worker's region scene is what the camera ray casts against. A root
/// whose parts would make the bodies it already has keeps them: an edit that
/// does not touch the actor (a name or a description,
/// `SceneObjectPart.cs` 1152–1157) leaves a falling body where it has
/// fallen. A root whose parts changed only friction or restitution gives the
/// bodies the new material in place (`JoltPrim.cs` 1382–1432). A root whose
/// parts changed only their size or shape re-cooks them where they are
/// (`JoltPrim.cs` 1141–1168): a lone part keeps its body and its handle, a
/// welded part keeps its place in its root's compound, and the old shape's
/// contacts go with the swap. Any other changed root loses the bodies it had
/// and gets the ones its parts make now.
pub(super) fn sync_prim_bodies(physics: &Physics, scene: &mut Scene, all: bool) {
    let roots = if all {
        scene.objects.physics_roots()
    } else {
        scene.objects.take_physics_dirty()
    };
    if roots.is_empty() {
        return;
    }
    let mut remove = Vec::new();
    let mut place = Vec::new();
    let mut materials = Vec::new();
    let mut recook = Vec::new();
    for root in roots {
        let prims = scene.objects.physics_prims(root);
        if let Some(old) = scene.physics_placed.remove(&root) {
            if old == prims {
                scene.physics_placed.insert(root, old);
                continue;
            }
            if material_only(&old, &prims) {
                materials.extend(
                    old.iter()
                        .zip(&prims)
                        .filter(|(was, now)| was != now)
                        .map(|(_, now)| (now.local, now.friction, now.restitution)),
                );
                scene.physics_placed.insert(root, prims);
                continue;
            }
            if shape_only(&old, &prims) {
                // `JoltPrim.Size` and `Shape` (`JoltPrim.cs` 1141–1168) re-cook
                // the part where it is: a lone part keeps its body and its
                // handle, and a welded part keeps its place in its root's
                // compound, whose rebuild replaces the root's body. The old
                // shape's contacts go with the swap, so what the old geometry
                // was touching is reported no more.
                recook.extend(
                    old.iter()
                        .zip(&prims)
                        .filter(|(was, now)| was.shape != now.shape)
                        .map(|(_, now)| *now),
                );
                scene.physics_placed.insert(root, prims);
                continue;
            }
            remove.extend(old.iter().map(|prim| prim.local));
        }
        if !prims.is_empty() {
            scene.physics_placed.insert(root, prims.clone());
        }
        place.extend(prims);
    }
    if !materials.is_empty()
        && let Err(error) = physics.set_scene_prim_materials(materials)
    {
        log::error!("ferroan-scene: physics materials: {error}");
    }
    if !recook.is_empty() {
        // The re-cook's own count is the readout for a part the guard refused:
        // `JoltPrim.Size` returns before the assignment, so that part keeps the
        // geometry the worker placed it with while `physics_placed` above already
        // carries the new shape. The warning is what the placement below makes for
        // the same shortfall, so a refused re-cook is not silent.
        let wanted = recook.len();
        match physics.recook_scene_prims(recook) {
            Ok(applied) if applied < wanted => log::warn!(
                "ferroan-scene: {applied} of {wanted} prims re-cooked in place; \
                 the rest keep the geometry the physics scene placed them with"
            ),
            Ok(_) => {}
            Err(error) => log::error!("ferroan-scene: physics re-cook: {error}"),
        }
    }
    if remove.is_empty() && place.is_empty() {
        return;
    }
    let wanted = place.len();
    match physics.sync_scene_prims(remove, place) {
        Ok(placed) if placed < wanted => {
            log::warn!("ferroan-scene: {placed} of {wanted} prims are in the physics scene")
        }
        Ok(_) => {}
        Err(error) => log::error!("ferroan-scene: physics prims: {error}"),
    }
}

/// Bring the worker's prims up to date, then hand it the new camera rays.
pub(super) fn hand_to_physics(physics: &Physics, scene: &mut Scene) {
    sync_prim_bodies(physics, scene, false);
    apply_complexity_refusals(physics, scene);
    submit_camera_rays(physics, scene);
    submit_scene_water(physics, scene);
    submit_inertia(physics, scene);
}

#[allow(clippy::too_many_arguments)]
pub(super) fn run(
    mut map: Option<Heightmap>,
    mut scene: Scene,
    rx: Receiver<Request>,
    inbound: Receiver<Inbound>,
    wake: Arc<AtomicBool>,
    ready: Sender<()>,
    frame_physics: FramePhysics,
    ossl: Arc<OsslGate>,
    throttles: EngineThrottles,
    bridge_tx: Sender<Request>,
) {
    let layers = map.as_ref().map(compress::land_layers).unwrap_or_default();
    // `TerrainModule.UpdateBakedMap` (`TerrainModule.cs` 752-758, Q624): when
    // `Scene.Bakedmap` is null the pin copies the loaded channel into
    // `m_baked`. The region installs the store's `bakedterrain` row through
    // `set_baked_terrain` when it has one; this copy is the no-row baseline
    // and covers the window before a row lands.
    if scene.baked.is_none() {
        scene.baked = map.as_ref().map(Heightmap::baked_copy);
    }
    // `Scene.Start()` (`Scene.cs` 1657) stamps `m_unixStartTime` before the
    // first frame runs, and `llGetEnv`'s `region_start_time` and
    // `region_up_time` read it (Q460). The top of the run loop is the same
    // instant: the scripts start below, and the clock the getters read is
    // the same one the difference comes from.
    scene.unix_start = scene.wall_now().secs;
    // The frame's own period, not `[Startup] FrameTime`. The region's ini
    // supplies `[Jolt]` and `[Startup] physics`. Drop detaches this thread;
    // the frame does not join it. Ordinary startup leaves `stock_heartbeat`
    // empty, so the drop box is not placed.
    let started = if let Some(heartbeat) = frame_physics.stock_heartbeat {
        Physics::for_stock_drop(heartbeat)
    } else {
        Physics::start(&frame_physics.config, FRAME_TIME)
    };
    let Ok(physics) = started else {
        return;
    };
    scene.camera_supported = physics.supports_camera_ray();
    // `PhysicsScene.Initialise` (`PhysicsScene.cs` 118-122): the region's
    // field and water are on the physics scene before the first request, so
    // the scene never steps without them. A map the worker refuses — not the
    // 256 m cell count, or a non-finite cell — leaves the region without a
    // field and is logged, as the C# module logs the refused terrain body.
    if let Some(map) = map.as_ref()
        && let Err(error) = physics.set_scene_terrain(map.cells())
    {
        log::error!("ferroan-scene: the startup terrain did not reach the worker: {error}");
    }
    if let Err(error) = physics.set_scene_water(scene.water_height) {
        log::error!("ferroan-scene: the startup water did not reach the worker: {error}");
    }
    // `ApplyPhysics` for each restored group as it joins the scene, before
    // the first viewer can attach.
    sync_prim_bodies(&physics, &mut scene, true);
    // `[Startup] Normalized55FPS` defaults to true (`Scene.cs` 1148).
    let normalized = frame_physics
        .config
        .get("Startup", "Normalized55FPS")
        .is_none_or(|raw| !raw.trim().eq_ignore_ascii_case("false"));
    let factor = statistics_fps_factor(normalized, FRAME_TIME);
    *crate::sim_stats::lock(&scene.script_clock.stats) = StatsShared::new(factor, Instant::now());
    match ScriptThread::start() {
        Ok(thread) => {
            install_ossl_gate(&thread, ossl);
            install_engine_throttles(&thread, throttles);
            // The scene-call bridge (Q432c): the script thread answers every
            // inline scene call of a session with an owner through this, on
            // the frame's own request channel. Installed before the first
            // request, as the gate is: a thread without one refuses every
            // scene call with the entry's own text.
            let facts_tx = bridge_tx.clone();
            let bridge = FrameBridge {
                tx: bridge_tx,
                in_flight: AtomicBool::new(false),
            };
            if let Err(error) = thread.set_scene_bridge(Arc::new(bridge)) {
                log::error!(
                    "ferroan-scene: the scene-call bridge did not reach the script thread: {error}"
                );
            }
            // The `llRequestSimulatorData` service body (Q460): the first
            // production lane body, installed before the first request as
            // the gate and the bridge are. The body runs on a lane worker
            // and reads the region's live facts through the frame's own
            // request channel — the clone above — because the frame thread
            // owns the scene state (D39) and a worker must not hold it.
            let lane = crate::simulator_data::registration(facts_tx);
            if let Err(error) = thread.lane_register("llRequestSimulatorData", lane) {
                log::error!(
                    "ferroan-scene: the simulator-data lane body did not reach the script thread: {error}"
                );
            }
            let thread = Arc::new(thread);
            // The run-time state the Time row's scene calls are answered
            // from (Q510): the shared clock and the per-session marks,
            // published by the thread at session admission and retired
            // where the session ends. The frame computes the answers while
            // the thread is blocked inside the call (D181).
            scene.script_runtime = Some(thread.shared_runtime());
            // The reporter's own timer (`SimStatsReporter.cs` 185–189).
            match Reporter::start(
                Arc::clone(&scene.script_clock.stats),
                Arc::clone(&thread),
                STATS_INTERVAL,
            ) {
                Ok(reporter) => scene.script_clock.reporter = Some(reporter),
                Err(error) => log::error!("ferroan-scene: sim stats reporter: {error}"),
            }
            scene.script_clock.thread = Some(thread);
        }
        Err(error) => log::error!("ferroan-scene: script thread: {error}"),
    }
    if ready.send(()).is_err() {
        return;
    }
    let mut frames = 0u64;
    let mut physics_pose = Pose {
        ready: false,
        last_count: 0,
        total_steps: 0,
        time_dilation_bits: 1.0f32.to_bits(),
        stock_box: None,
    };
    let mut next = Instant::now() + frame_wait();
    loop {
        drain_inbound(&inbound, &wake, &mut scene, map.as_mut());
        hand_to_physics(&physics, &mut scene);
        let now = Instant::now();
        let wait = next.saturating_duration_since(now);
        if wait.is_zero() {
            // Pose after the reply, then the stand-in. The reply carries the
            // stock drop box only when that scenario is running. An ordinary
            // region leaves it absent. P3.76 is what removes the stand-in. A refused
            // heartbeat is logged and leaves the queued ray and body in place.
            // The time is not dropped without a trace. Physics off skips the
            // worker and keeps the last dilation word. Objects and presences
            // still run. The next successful heartbeat answers the queued ray
            // and inserts the queued body before the step.
            if scene.physics_enabled {
                match take_physics_heartbeat(&physics, &mut scene) {
                    Ok(pose) => {
                        scene
                            .time_dilation
                            .store(pose.time_dilation_bits, Ordering::Release);
                        physics_pose = pose;
                    }
                    Err(error) => log::error!("ferroan-scene: physics heartbeat: {error}"),
                }
            }
            // `DrainCameraRays` answers before the step, inside `Simulate`.
            // Physics off answers nothing queued, but a worker that has gone
            // is still a miss here, so no reply waits on a paused region.
            deliver_camera_replies(&mut scene);
            frames = tick(&mut scene, map.as_mut(), frames);
            // The `llGetEnv` handler's mirror of the counter (Q460): the
            // handler runs inside `answer`, which the request arms read the
            // counter through, and the loop's own copy stays for
            // `Request::Frames`.
            scene.frame_count = frames;
            note_script_frame(&mut scene);
            pump_remote_data(&mut scene);
            next = next_tick(next, now);
            continue;
        }
        let request = match rx.recv_timeout(wait) {
            Ok(request) => request,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        // A call sees every post its caller made before it.
        drain_inbound(&inbound, &wake, &mut scene, map.as_mut());
        hand_to_physics(&physics, &mut scene);
        // A sample goes to the worker even when the heartbeat is skipped.
        #[cfg(test)]
        let request = match request {
            Request::SamplePhysics { reply } => {
                let _ = reply.send(physics.sample());
                continue;
            }
            Request::SceneWaterHeight { reply } => {
                let _ = reply.send(physics.scene_water_height());
                continue;
            }
            Request::SceneTerrainHeight { x, y, reply } => {
                let _ = reply.send(physics.scene_terrain_height_at(x, y));
                continue;
            }
            Request::GetInertiaData { local_id, reply } => {
                let _ = reply.send(scene.inertia_answer(&physics, local_id));
                continue;
            }
            Request::InertiaState { root, reply } => {
                let _ = reply.send(inertia_observation_for_test(&scene, root));
                continue;
            }
            Request::TaintTerrain { x, y, value, reply } => {
                if let Some(map) = map.as_mut() {
                    map.assign_cell(x, y, value);
                }
                let _ = reply.send(());
                continue;
            }
            other => other,
        };
        if !answer(
            request,
            &mut scene,
            map.as_ref(),
            &layers,
            frames,
            physics_pose,
            Some(&physics),
        ) {
            break;
        }
        // An edit, rez or delete the request made reaches the worker now.
        hand_to_physics(&physics, &mut scene);
        // A local teleport stands a sitter up (`StandUp`), which sends.
        scene.send_animation_packs();
    }
}

/// One frame: step every avatar, run `ScenePresence.Update` on each, count
/// the frame, and send the minimap dots on every 50th. Returns the count.
pub(super) fn tick(scene: &mut Scene, map: Option<&mut Heightmap>, frames: u64) -> u64 {
    scene.schedule_rez_follow_ups(false);
    step_avatars(&mut scene.presences, map.as_deref());
    consider_children(scene, scene_now_ms());
    // The delayed stop's `AddNewMovement` can change the movement state.
    scene.send_animation_packs();
    // `EventManagerOnClientMovement` after the avatar has moved. A teleport
    // only stores the new position; this is the send on the next tick.
    note_parcel_crossings(scene);
    update_presences(scene);
    heartbeat_end(scene);
    scene.send_animation_packs();
    // `HandleAppearanceUpdateTimer`: a due `AgentSetAppearance` broadcast and
    // row write. C#'s timer is a separate 500 ms loop; the frame's tick stands
    // in for it, so each fires at the first tick past its deadline.
    scene.appearance_due(Instant::now());
    // `BotManager`'s nav poll (Q634): the same 500 ms stand-in for the pin's
    // timer (BotManager.cs 161-162, 190-193), reading the poses `step_avatars`
    // integrated above and advancing waypoints, waits and follows.
    scene.nav_poll_due(Instant::now(), map.as_deref());
    // `ExpiringCacheOS`'s 10 s purge timer (`ExpiringCacheOS.cs` 65-68,
    // 101-144), for the `ParcelInfoRequest` reply cache (Q701b): the same
    // stand-in, each purge running at the first tick past its deadline.
    scene.parcel_info.purge(Instant::now());
    // `Scene.Update` counts the frame first, then tests it.
    let frames = frames.saturating_add(1);
    // `Scene.MainTask`'s terrain wiring (`Scene.cs` 1769-1777 at Pin10,
    // 1768-1776 at the Pin8 this row cites; the same loop in both): the
    // check runs on `Frame % 4 == 0`, the tick on
    // `Frame % m_update_terrain == 0`, the check first when a frame is due
    // for both. A region without a heightmap has no terrain to check or
    // store, as the pin's module never runs without its channel.
    if let Some(map) = map {
        if frames.is_multiple_of(TERRAIN_CHECK_EVERY_FRAMES) {
            scene.terrain_check(map);
        }
        if frames.is_multiple_of(scene.update_terrain_every_n_frames) {
            scene.terrain_tick(map);
        }
    }
    if frames.is_multiple_of(COARSE_EVERY_FRAMES) {
        scene.send_coarse_locations();
    }
    // The frame's OnFrame (`Scene.cs` 1871–1878), which `WindModule.WindUpdate`
    // subscribes to: the rate gate, the prune, the generation and the packet
    // every open viewer gets.
    scene.send_wind();
    scene.note_occupancy();
    if !scene.backup_stopped {
        scene.maybe_backup(frames);
    }
    frames
}

/// `PhloxEngine.cs` 1877: the bounded wait after `on_damage` is skipped when the
/// thread that raised the damage IS the script thread, because a handler posted to
/// that thread could never run while the door waits for it. `script` is the script
/// thread's id when one is installed and `None` otherwise, in which case there is
/// no delivery that could post a handler either, so the door waits.
///
/// The comparison takes the caller's id rather than reading the current thread:
/// the frame thread answers the request, and reading `std::thread::current()`
/// there could never answer the question.
pub(super) fn may_wait_for(caller: ThreadId, script: Option<ThreadId>) -> bool {
    script.is_none_or(|thread| caller != thread)
}

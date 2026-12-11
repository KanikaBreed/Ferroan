// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The damage door and the heal tick through the frame thread (P5.82, Q572).
//!
//! Every test here drives the public frame API and reads the presence's own
//! viewer's feed, so what is checked is the packet the viewer would be sent, not
//! a counter. The one exception is
//! `the_scene_reads_the_caller_it_was_handed_on_its_own_request_path`, which
//! drives `Scene::apply_damage` itself: the public API takes no thread, so the
//! caller id the frame captures is its own and can never match an installed
//! script thread's from outside. The throwing-delivery tests read their feed
//! like the rest and count the two triggers their delivery does *not* throw
//! from, to tell "the door carried on" from "the door stopped". The pin's
//! numbers are in [Q572's found entry](../../../../../docs/found/Q572.md) and
//! the C# recording beside them.

use super::*;
use crate::health::{
    Contact, ContactPart, DamageBatch, DamageDone, DamageEntry, DamageListener, DamageOutcome,
    DamagePosted, ON_DAMAGE_WAIT_MS, TYPE_GENERIC, TYPE_IMPACT, collision_damage,
};
use std::sync::Mutex;

const AGENT: Uuid = Uuid::from_u128(0x5732_0000_0000_0000_0000_0000_0000_0001);
const SOURCE: Uuid = Uuid::from_u128(0x5732_0000_0000_0000_0000_0000_0000_0002);
const OWNER: Uuid = Uuid::from_u128(0x5732_0000_0000_0000_0000_0000_0000_0003);

/// What the installed delivery saw, in the order the door raised it.
#[derive(Default)]
struct Recorder {
    damage: AtomicUsize,
    applied: AtomicUsize,
    seen: Mutex<Vec<DamageEntry>>,
    landed: Mutex<Vec<DamageEntry>>,
    kills: Mutex<Vec<(u32, Uuid)>>,
}

impl DamageListener for Recorder {
    fn avatar_damage(&self, _agent: Uuid, batch: &DamageBatch) -> DamagePosted {
        self.damage.fetch_add(1, Ordering::Relaxed);
        *self.seen.lock().unwrap_or_else(|e| e.into_inner()) = batch.snapshot();
        // Nothing posted, so the door waits for nothing: the pin's
        // `handler == null` case (`EventManager.cs` 2515).
        DamagePosted::none()
    }

    fn avatar_damage_applied(&self, _agent: Uuid, batch: &DamageBatch) {
        self.applied.fetch_add(1, Ordering::Relaxed);
        *self.landed.lock().unwrap_or_else(|e| e.into_inner()) = batch.snapshot();
    }

    fn avatar_kill(&self, killer_local_id: u32, agent: Uuid) {
        self.kills
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((killer_local_id, agent));
    }
}

impl Recorder {
    fn counts(&self) -> (usize, usize) {
        (
            self.damage.load(Ordering::Relaxed),
            self.applied.load(Ordering::Relaxed),
        )
    }

    fn seen(&self) -> Vec<DamageEntry> {
        self.seen.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn landed(&self) -> Vec<DamageEntry> {
        self.landed
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn kills(&self) -> Vec<(u32, Uuid)> {
        self.kills.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

/// The `HealthMessage` values the viewer's feed holds, in queue order.
fn health_packets(feed: &ViewerFeed) -> Vec<f32> {
    feed.take_avatar_packets(usize::MAX)
        .into_iter()
        .filter_map(|packet| match packet {
            AvatarPacket::Health(health) => Some(health),
            _ => None,
        })
        .collect()
}

/// Attach, log in and arrive, so the presence is a root the heal tick runs for
/// (`arrive_at_rest`, 3808–3813), and install `recorder` as the delivery.
fn rooted(frame: &TerrainFrame, agent: Uuid, viewer_god: bool) -> Arc<ViewerFeed> {
    let feed = frame.new_feed();
    let seeds = Arc::new(AtomicBool::new(false));
    let link = ViewerLink {
        feed: Arc::clone(&feed),
        seeds_sent: Arc::clone(&seeds),
        circuit_open: Arc::new(AtomicBool::new(true)),
        look: look_of(&agent.as_u128().to_string()),
        teleport_flags: 1 << 7,
        rights: DeleteRights::default(),
        viewer_god,
    };
    frame.attach(agent, link).unwrap().blocking_wait().unwrap();
    seeds.store(true, Ordering::Release);
    frame.handshake_reply(agent, 0x7).unwrap();
    login(frame, agent, pose_at([128.0, 128.0, 25.0]));
    reuse(frame, agent);
    wait_frames(frame, 2);
    feed
}

fn damage(amount: f32, local_id: u32) -> DamageBatch {
    DamageBatch::new(vec![DamageEntry::new(
        SOURCE,
        OWNER,
        local_id,
        amount,
        TYPE_GENERIC,
    )])
}

fn land(frame: &TerrainFrame, agent: Uuid, batch: DamageBatch, announce: bool) -> DamageOutcome {
    frame
        .apply_damage(agent, batch, announce)
        .unwrap()
        .blocking_wait()
        .unwrap()
        .expect("the door landed")
}

#[test]
fn the_door_lands_through_the_frame_and_sends_the_health_message() {
    let frame = TerrainFrame::start_without_map().unwrap();
    let feed = rooted(&frame, AGENT, false);
    let recorder = Arc::new(Recorder::default());
    frame
        .set_damage_listener(Some(Arc::clone(&recorder) as Arc<dyn DamageListener>))
        .unwrap()
        .blocking_wait()
        .unwrap();

    // 598: a presence starts invulnerable, so the guard at 5822 takes the batch
    // and the viewer is told nothing.
    let batch = damage(10.0, 77);
    assert!(
        frame
            .apply_damage(AGENT, batch.clone(), true)
            .unwrap()
            .blocking_wait()
            .unwrap()
            .is_none()
    );
    assert_eq!(recorder.counts(), (0, 0));
    assert!(health_packets(&feed).is_empty());

    // The land row's flag cleared, the door lands 10.0 and announces it.
    frame
        .set_invulnerable(AGENT, false)
        .unwrap()
        .blocking_wait()
        .unwrap();
    let outcome = land(&frame, AGENT, batch.clone(), true);
    assert_eq!(outcome.send, Some(90.0));
    assert!(!outcome.dead);
    assert_eq!(outcome.kill, None);
    // 5826 and 5845: on_damage ran before the amounts landed and final_damage
    // after, both with the one entry.
    assert_eq!(recorder.counts(), (1, 1));
    assert_eq!(
        recorder.seen(),
        vec![DamageEntry::new(SOURCE, OWNER, 77, 10.0, TYPE_GENERIC)]
    );
    assert_eq!(recorder.landed(), recorder.seen());
    assert!(recorder.kills().is_empty());

    // The `HealthMessage` the answer named is on the viewer's task outbox.
    wait_frames(&frame, 2);
    let sent = health_packets(&feed);
    assert_eq!(sent.first(), Some(&90.0));
}

#[test]
fn the_heal_tick_sends_after_the_door_damaged_the_presence() {
    let frame = TerrainFrame::start_without_map().unwrap();
    let feed = rooted(&frame, AGENT, false);
    frame
        .set_invulnerable(AGENT, false)
        .unwrap()
        .blocking_wait()
        .unwrap();
    // 1243 and 1047–1048: the constructor's rate is 0.5, so the per-frame value
    // is 0.5 * FRAME_TIME.
    assert_eq!(0.5 * FRAME_TIME, 0.04545);
    let outcome = land(&frame, AGENT, damage(10.0, 77), true);
    assert_eq!(outcome.send, Some(90.0));
    // The door does not write `lastHealthSent` (1316, 1350 and 1355), so it is
    // still 0 and the first tick's change is past 1.0: one send, then silence
    // until the health has moved a whole point past it (1353).
    wait_frames(&frame, 3);
    let sent = health_packets(&feed);
    assert!(sent.len() >= 2, "the door's send and the tick's: {sent:?}");
    assert_eq!(sent[0], 90.0);
    assert!(
        sent[1] > 90.0 && sent[1] < 91.0,
        "the tick healed by {}",
        sent[1] - 90.0
    );
}

#[test]
fn the_door_stays_silent_under_one_point_without_announce() {
    let frame = TerrainFrame::start_without_map().unwrap();
    let feed = rooted(&frame, AGENT, false);
    frame
        .set_invulnerable(AGENT, false)
        .unwrap()
        .blocking_wait()
        .unwrap();
    // 5853–5854: the collision path's rule against per-frame spam. A hit of
    // 0.5 with `announce` false sends nothing, and the health is 99.5 — which
    // the heal tick then reports, because its own change from `lastHealthSent`
    // 0 is past 1.0.
    let outcome = land(&frame, AGENT, damage(0.5, 77), false);
    assert_eq!(outcome.send, None);
    wait_frames(&frame, 3);
    let sent = health_packets(&feed);
    assert_eq!(sent.len(), 1, "only the tick sends: {sent:?}");
    assert!(sent[0] > 99.0 && sent[0] < 100.0, "health was {}", sent[0]);
}

#[test]
fn the_death_sends_and_fires_the_kill_once() {
    let frame = TerrainFrame::start_without_map().unwrap();
    let feed = rooted(&frame, AGENT, false);
    let recorder = Arc::new(Recorder::default());
    frame
        .set_damage_listener(Some(Arc::clone(&recorder) as Arc<dyn DamageListener>))
        .unwrap()
        .blocking_wait()
        .unwrap();
    frame
        .set_invulnerable(AGENT, false)
        .unwrap()
        .blocking_wait()
        .unwrap();
    // 5840–5851: health 0, the client told, and `TriggerAvatarKill` once with
    // the killing entry's local id.
    let outcome = land(&frame, AGENT, damage(100.0, 77), true);
    assert!(outcome.dead);
    assert_eq!(outcome.kill, Some(77));
    assert_eq!(outcome.send, Some(0.0));
    assert_eq!(recorder.kills(), vec![(77, AGENT)]);
    assert_eq!(recorder.counts(), (1, 1));
    wait_frames(&frame, 2);
    let sent = health_packets(&feed);
    // 5848: the death send. The presence keeps healing after it (1344 tests
    // nothing for death), but a tick from health 0 changes by the per-frame
    // value alone, which is not past 1.0 from `lastHealthSent` 0, so the viewer
    // hears nothing more until the health has climbed a whole point (1353).
    assert_eq!(sent, vec![0.0], "the dead presence: {sent:?}");
}

#[test]
fn a_god_viewer_takes_nothing() {
    let frame = TerrainFrame::start_without_map().unwrap();
    let feed = rooted(&frame, AGENT, true);
    frame
        .set_invulnerable(AGENT, false)
        .unwrap()
        .blocking_wait()
        .unwrap();
    // 5748 and 5822: `IsViewerUIGod` takes nothing, before the batch is built.
    assert!(
        frame
            .apply_damage(AGENT, damage(10.0, 77), true)
            .unwrap()
            .blocking_wait()
            .unwrap()
            .is_none()
    );
    wait_frames(&frame, 2);
    assert!(health_packets(&feed).is_empty());
}

#[test]
fn an_injected_contact_batch_lands_through_the_door() {
    let frame = TerrainFrame::start_without_map().unwrap();
    let feed = rooted(&frame, AGENT, false);
    frame
        .set_invulnerable(AGENT, false)
        .unwrap()
        .blocking_wait()
        .unwrap();
    // The Phase 3 collision rows feed this; the test injects the contact set, as
    // P3.23d injects a wind sample. A ground fall at -10 m/s is 0.01 * 100.
    let contacts = [Contact {
        local_id: 0,
        relative_speed: -10.0,
    }];
    let part = |local_id: u32| {
        Some(ContactPart {
            uuid: SOURCE,
            owner: OWNER,
            local_id,
            damage: 0.0,
            volume_detect: false,
            // A standalone prim is its own root; the contact here is the
            // ground's, so the lookup is never read.
            root_local_id: local_id,
        })
    };
    // 598: the presence the batch is built for is a cleared one, as the frame's
    // own is after `set_invulnerable`.
    let mut presence = crate::health::AvatarHealth::new(FRAME_TIME);
    presence.set_invulnerable(false);
    let built = collision_damage(&presence, false, &contacts, part).expect("the ground batch");
    assert_eq!(built.entries.len(), 1);
    assert_eq!(built.entries[0].damage_type, TYPE_IMPACT);
    // 5794–5795: the collision path applies its batch with `announce` false, and
    // 5853 sends only past 1.0. A 10 m/s ground fall is `0.01f * -10f * -10f`,
    // which lands as 0.99999994 in `f32`; taking that from 100.0 rounds to
    // exactly 99.0, so the change from the pre-batch health the door captured
    // (`startHealth`, 5827) is 1.0 and `> 1.0` refuses the send — the rule
    // against per-frame spam. The pin's recording of this case says `health 99`
    // with no `sent` line.
    //
    // The amount is asserted here as well as in the replay: computing the ground
    // formula in `f64` would give 1.0, whose change is 1.0 and which also
    // refuses, so the silence below would pass a wider `f32` than the pin's.
    assert!((built.entries[0].amount - 0.99999994).abs() < 1e-8);
    let outcome = land(
        &frame,
        AGENT,
        DamageBatch::new(built.entries.clone()),
        false,
    );
    assert_eq!(outcome.send, None);
    assert!(!outcome.dead);
    // The heal tick then reports the health it found: its change from
    // `lastHealthSent` 0 is past 1.0, so one send, just under 100.
    wait_frames(&frame, 3);
    let sent = health_packets(&feed);
    assert_eq!(sent.len(), 1, "only the tick sends: {sent:?}");
    assert!(sent[0] > 99.0 && sent[0] < 100.0, "health was {}", sent[0]);
}

#[test]
fn a_faster_ground_fall_announces_through_the_collision_path() {
    let frame = TerrainFrame::start_without_map().unwrap();
    let feed = rooted(&frame, AGENT, false);
    frame
        .set_invulnerable(AGENT, false)
        .unwrap()
        .blocking_wait()
        .unwrap();
    // 20 m/s is 0.01 * 400 = 4.0, past the 1.0 the announce rule wants.
    let contacts = [Contact {
        local_id: 0,
        relative_speed: -20.0,
    }];
    let mut presence = crate::health::AvatarHealth::new(FRAME_TIME);
    presence.set_invulnerable(false);
    let built = collision_damage(&presence, false, &contacts, |_| None).expect("the ground batch");
    assert!((built.entries[0].amount - 4.0).abs() < 1e-5);
    let outcome = land(&frame, AGENT, DamageBatch::new(built.entries), false);
    assert_eq!(outcome.send, Some(96.0));
    wait_frames(&frame, 2);
    let sent = health_packets(&feed);
    assert_eq!(sent.first(), Some(&96.0), "the door announced it: {sent:?}");
}

#[test]
fn the_region_damage_flag_round_trips() {
    let frame = TerrainFrame::start_without_map().unwrap();
    // `RegionSettings.cs` 148–152 defaults it false, and the scene starts false
    // until the region installs the stored row.
    assert!(!frame.allow_damage(None).unwrap().blocking_wait().unwrap());
    assert!(
        frame
            .allow_damage(Some(true))
            .unwrap()
            .blocking_wait()
            .unwrap()
    );
    assert!(frame.allow_damage(None).unwrap().blocking_wait().unwrap());
    assert!(
        !frame
            .allow_damage(Some(false))
            .unwrap()
            .blocking_wait()
            .unwrap()
    );
    assert!(!frame.allow_damage(None).unwrap().blocking_wait().unwrap());
}

#[test]
fn a_removed_delivery_leaves_the_door_on_the_pins_null_handler_case() {
    let frame = TerrainFrame::start_without_map().unwrap();
    rooted(&frame, AGENT, false);
    let recorder = Arc::new(Recorder::default());
    frame
        .set_damage_listener(Some(Arc::clone(&recorder) as Arc<dyn DamageListener>))
        .unwrap()
        .blocking_wait()
        .unwrap();
    frame
        .set_invulnerable(AGENT, false)
        .unwrap()
        .blocking_wait()
        .unwrap();
    let outcome = land(&frame, AGENT, damage(10.0, 77), true);
    assert_eq!(outcome.send, Some(90.0));
    assert_eq!(recorder.counts(), (1, 1));
    frame
        .set_damage_listener(None)
        .unwrap()
        .blocking_wait()
        .unwrap();
    let outcome = land(&frame, AGENT, damage(10.0, 77), true);
    // 5826 and 5845 raise nothing without a subscriber, and the arithmetic is
    // the same: health 80 and the announce rule sends it.
    assert_eq!(outcome.send, Some(80.0));
    assert_eq!(
        recorder.counts(),
        (1, 1),
        "the removed delivery heard nothing"
    );
}

#[test]
fn the_wait_is_skipped_only_on_the_scripts_own_thread() {
    // `PhloxEngine.cs` 1877. The frame thread answers the damage request, so the
    // caller's id travels in the request and `may_wait_for` compares it with the
    // script thread's. Reading the current thread where the door runs could never
    // answer the question: that is the frame thread, and it is never the script
    // thread, so the skip would be unreachable from the production path and the
    // frame thread would block the whole bound on a handler that could not run.
    let caller = std::thread::current().id();
    let script = std::thread::spawn(|| std::thread::current().id())
        .join()
        .expect("the thread answered its own id");
    assert_ne!(caller, script);
    let may_wait_for = crate::frame::may_wait_for;
    assert!(may_wait_for(caller, None), "no script thread installed");
    assert!(
        may_wait_for(caller, Some(script)),
        "a caller that is not the script thread waits"
    );
    assert!(
        !may_wait_for(script, Some(script)),
        "the script thread's own damage does not wait"
    );
}

/// A delivery that posts one handler and never signals it, so the completion stays
/// above zero and the door's bound is the only thing that ends the wait. Nothing
/// adjusts the batch, which is what the pin's `posted > 0` and an unfinished
/// handler leave (1888–1890).
struct Silent;

impl DamageListener for Silent {
    fn avatar_damage(&self, _agent: Uuid, _batch: &DamageBatch) -> DamagePosted {
        let done = DamageDone::new();
        done.add_count();
        DamagePosted::new(1, done)
    }

    fn avatar_damage_applied(&self, _agent: Uuid, _batch: &DamageBatch) {}

    fn avatar_kill(&self, _killer_local_id: u32, _agent: Uuid) {}
}

/// A scene with one vulnerable presence and `delivery` installed as its
/// delivery, and the script thread the frame's own start installs (4729–4742).
fn damaged_scene(delivery: Arc<dyn DamageListener>) -> (Scene, Arc<ScriptThread>) {
    let mut scene = object_scene(
        Vec::new(),
        crate::culling::settings(true, true, 5000.0, 32.0),
    );
    let mut avatar = Avatar::new(AGENT, pose_at([0.0, 0.0, 22.0]), false);
    // 598: a presence starts invulnerable and the guard at 5822 takes the batch.
    avatar.health.set_invulnerable(false);
    scene.presences.insert(AGENT, avatar);
    scene.damage_listener = Some(delivery);
    let script = Arc::new(ScriptThread::start().expect("the script thread started"));
    scene.script_clock.thread = Some(Arc::clone(&script));
    (scene, script)
}

#[test]
fn the_scene_reads_the_caller_it_was_handed_on_its_own_request_path() {
    // `PhloxEngine.cs` 1877 on the line the frame thread runs. The helper test
    // above covers the comparison, but reverting `Scene::apply_damage` to read
    // `std::thread::current()` would still pass it: that is this test thread, not
    // the script thread, and on the frame thread it is never the script thread,
    // so the skip would be unreachable and every damage a script row raised would
    // pay the whole bound on a handler that cannot run. Here the caller id is the
    // installed script thread's and the door must come back at once; a caller the
    // installed thread is not must pay the bound, so a `may_wait` that were always
    // false fails the second half.
    let (mut scene, script) = damaged_scene(Arc::new(Silent) as Arc<dyn DamageListener>);
    let batch = || {
        DamageBatch::new(vec![DamageEntry::new(
            SOURCE,
            OWNER,
            77,
            20.0,
            TYPE_GENERIC,
        )])
    };

    let started = Instant::now();
    let outcome = scene
        .apply_damage(AGENT, batch(), true, script.id())
        .expect("the presence is there");
    let skipped = started.elapsed();
    assert!(
        skipped < Duration::from_millis(200),
        "the script thread's own damage waited {skipped:?} for a handler that never signals"
    );
    assert_eq!(outcome.send, Some(80.0), "the handler had not adjusted");

    let other = std::thread::spawn(|| std::thread::current().id())
        .join()
        .expect("the thread answered its own id");
    assert_ne!(other, script.id());
    let started = Instant::now();
    let outcome = scene
        .apply_damage(AGENT, batch(), true, other)
        .expect("the presence is there");
    let waited = started.elapsed();
    assert!(
        waited >= Duration::from_millis(ON_DAMAGE_WAIT_MS),
        "the wait ended after {waited:?}, short of the {ON_DAMAGE_WAIT_MS} ms bound"
    );
    assert_eq!(outcome.send, Some(60.0), "the second batch lands on 80");
}

/// The trigger a delivery throws from, named by the SL event each raise posts.
#[derive(Clone, Copy, PartialEq)]
enum Throws {
    OnDamage,
    FinalDamage,
    OnDeath,
}

/// A delivery that throws from the one trigger it is built for, as a handler
/// whose post or detect build failed would, and counts the other two raises so
/// a test can tell "the door carried on" from "the door stopped". The pin's
/// three triggers each catch a delegate that threw per handler, log it and
/// carry on (`EventManager.cs` 2519–2523, 2534–2538, 2552–2557), and
/// `PhloxEngine`'s one subscriber wraps its whole posting loop as well
/// (`PhloxEngine.cs` 1874–1890), so a handler that throws neither stops the
/// door nor fails the recording that subscribes: the damage lands anyway.
struct Thrower {
    at: Throws,
    applied: AtomicUsize,
    kills: AtomicUsize,
}

impl DamageListener for Thrower {
    fn avatar_damage(&self, _agent: Uuid, _batch: &DamageBatch) -> DamagePosted {
        if self.at == Throws::OnDamage {
            panic!("q572: the on_damage delivery threw");
        }
        DamagePosted::none()
    }

    fn avatar_damage_applied(&self, _agent: Uuid, _batch: &DamageBatch) {
        if self.at == Throws::FinalDamage {
            panic!("q572: the final_damage delivery threw");
        }
        self.applied.fetch_add(1, Ordering::Relaxed);
    }

    fn avatar_kill(&self, _killer_local_id: u32, _agent: Uuid) {
        if self.at == Throws::OnDeath {
            panic!("q572: the on_death delivery threw");
        }
        self.kills.fetch_add(1, Ordering::Relaxed);
    }
}

fn thrower(frame: &TerrainFrame, at: Throws) -> Arc<Thrower> {
    let thrower = Arc::new(Thrower {
        at,
        applied: AtomicUsize::new(0),
        kills: AtomicUsize::new(0),
    });
    frame
        .set_damage_listener(Some(Arc::clone(&thrower) as Arc<dyn DamageListener>))
        .unwrap()
        .blocking_wait()
        .unwrap();
    thrower
}

#[test]
fn a_delivery_that_throws_in_on_damage_still_lands_the_batch() {
    // EventManager.cs 2519–2523 and PhloxEngine.cs 1874–1890: the trigger logs
    // the delegate that threw and the walk carries on, so ApplyDamage's landing
    // (5829–5837) runs and the amounts land unadjusted: 100 - 10 = 90, and the
    // announce rule sends it. The door then raises the other two triggers, whose
    // own catches (2534–2538, 2552–2557) let final_damage run.
    let frame = TerrainFrame::start_without_map().unwrap();
    let feed = rooted(&frame, AGENT, false);
    frame
        .set_invulnerable(AGENT, false)
        .unwrap()
        .blocking_wait()
        .unwrap();
    let thrower = thrower(&frame, Throws::OnDamage);

    let outcome = land(&frame, AGENT, damage(10.0, 77), true);
    assert_eq!(outcome.send, Some(90.0), "the batch landed unadjusted");
    assert!(!outcome.dead);
    assert_eq!(
        thrower.applied.load(Ordering::Relaxed),
        1,
        "the door carried on to final_damage"
    );
    assert_eq!(thrower.kills.load(Ordering::Relaxed), 0);
    wait_frames(&frame, 2);
    let sent = health_packets(&feed);
    assert_eq!(sent.first(), Some(&90.0), "the viewer was told: {sent:?}");
    // The frame thread survived the panic: a later request is still answered.
    assert!(
        frame.allow_damage(None).unwrap().blocking_wait().is_ok(),
        "the frame thread survived the panic: a later request is still answered"
    );
}

#[test]
fn a_delivery_that_throws_in_final_damage_still_completes_the_death() {
    // 2534–2538: the applied trigger's catch lets ApplyDamage carry on to the
    // death branch (5847–5851): health 0, the client told, TriggerAvatarKill
    // once with the killing entry's local id.
    let frame = TerrainFrame::start_without_map().unwrap();
    let feed = rooted(&frame, AGENT, false);
    frame
        .set_invulnerable(AGENT, false)
        .unwrap()
        .blocking_wait()
        .unwrap();
    let thrower = thrower(&frame, Throws::FinalDamage);

    let outcome = land(&frame, AGENT, damage(100.0, 77), true);
    assert!(outcome.dead);
    assert_eq!(outcome.kill, Some(77));
    assert_eq!(outcome.send, Some(0.0));
    assert_eq!(
        thrower.kills.load(Ordering::Relaxed),
        1,
        "the door carried on to the kill"
    );
    wait_frames(&frame, 2);
    let sent = health_packets(&feed);
    assert_eq!(sent.first(), Some(&0.0), "the death send: {sent:?}");
    assert!(
        frame.allow_damage(None).unwrap().blocking_wait().is_ok(),
        "the frame thread survived the panic: a later request is still answered"
    );
}

#[test]
fn a_delivery_that_throws_in_the_kill_still_returns_the_death() {
    // 2552–2557: the kill trigger is the last of ApplyDamage's raises, and its
    // catch is inside it, so the death answer and the HealthMessage the frame
    // sends after the door return still happen; only the delivery failed.
    let frame = TerrainFrame::start_without_map().unwrap();
    let feed = rooted(&frame, AGENT, false);
    frame
        .set_invulnerable(AGENT, false)
        .unwrap()
        .blocking_wait()
        .unwrap();
    let thrower = thrower(&frame, Throws::OnDeath);

    let outcome = land(&frame, AGENT, damage(100.0, 77), true);
    assert!(outcome.dead);
    assert_eq!(outcome.kill, Some(77));
    assert_eq!(outcome.send, Some(0.0));
    assert_eq!(
        thrower.applied.load(Ordering::Relaxed),
        1,
        "final_damage ran before the kill threw"
    );
    wait_frames(&frame, 2);
    let sent = health_packets(&feed);
    assert_eq!(sent.first(), Some(&0.0), "the death send: {sent:?}");
    assert!(
        frame.allow_damage(None).unwrap().blocking_wait().is_ok(),
        "the frame thread survived the panic: a later request is still answered"
    );
}

/// A delivery that rewrites the entry's amount and then throws, the shape of an
/// `llAdjustDamage` handler that fails after writing. The pin's catch does not
/// roll the list back (`EventManager.cs` 2519–2523 logs and carries on with
/// what stands in the batch), so the adjustment written before the throw lands.
struct AdjustThenThrow;

impl DamageListener for AdjustThenThrow {
    fn avatar_damage(&self, _agent: Uuid, batch: &DamageBatch) -> DamagePosted {
        batch.adjust(0, 5.0);
        panic!("q572: the on_damage delivery threw after adjusting");
    }

    fn avatar_damage_applied(&self, _agent: Uuid, _batch: &DamageBatch) {}

    fn avatar_kill(&self, _killer_local_id: u32, _agent: Uuid) {}
}

#[test]
fn a_delivery_that_adjusts_before_it_throws_lands_the_adjustment() {
    let frame = TerrainFrame::start_without_map().unwrap();
    let feed = rooted(&frame, AGENT, false);
    frame
        .set_invulnerable(AGENT, false)
        .unwrap()
        .blocking_wait()
        .unwrap();
    frame
        .set_damage_listener(Some(Arc::new(AdjustThenThrow) as Arc<dyn DamageListener>))
        .unwrap()
        .blocking_wait()
        .unwrap();

    // The catch leaves the batch as it stands (2519–2523), so the 5.0 written
    // before the throw lands: 100 - 5 = 95, and the announce rule sends it.
    let outcome = land(&frame, AGENT, damage(10.0, 77), true);
    assert_eq!(outcome.send, Some(95.0), "the adjustment landed");
    wait_frames(&frame, 2);
    let sent = health_packets(&feed);
    assert_eq!(sent.first(), Some(&95.0), "the viewer was told: {sent:?}");
    assert!(
        frame.allow_damage(None).unwrap().blocking_wait().is_ok(),
        "the frame thread survived the panic: a later request is still answered"
    );
}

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
// Source/OpenSim.Region.Framework/Scenes/DamageEntry.cs 1–6 carries
// (c) 2026 Legion Builds under the Mozilla Public License, v. 2.0:
//
// Copyright (c) 2026 Legion Builds
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// Copyright (c) 2015, InWorldz Halcyon Developers
// All rights reserved.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions are met:
//
//   * Redistributions of source code must retain the above copyright notice, this
//     list of conditions and the following disclaimer.
//
//   * Redistributions in binary form must reproduce the above copyright notice,
//     this list of conditions and the following disclaimer in the documentation
//     and/or other materials provided with the distribution.
//
//   * Neither the name of halcyon nor the names of its
//     contributors may be used to endorse or promote products derived from
//     this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
// AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
// DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
// FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
// DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
// SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
// CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
// OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
// OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
//
// Cite Source/Phlox.ScriptEngine/PhloxEngine.cs 1–29. The full Halcyon terms are
// also in licenses/Halcyon.txt.
//
// This port remains available under the three licences above and forms part of
// Ferroan's MIT-licensed work.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.Framework/Scenes/ScenePresence.cs
//     (`m_health`, `m_healRate` and `m_healRatePerFrame` 391–393; `Invulnerable`
//      598–609; `Health` and `HealRate` 1029–1053; the constructor's
//      `HealRate = 0.5f` 1243; `lastHealthSent` and the heal tick 1316–1358; the
//      collision damage batch 5747–5795; `setHealthWithUpdate` 5799–5803 and
//      `ApplyDamage` 5815–5855)
//   Source/OpenSim.Region.Framework/Scenes/Scene.cs
//     (`DeleteSceneObject` 2934–2983 and `UnlinkSceneObject` 2992–3015: the
//      collision path's deletion runs the scene's own)
//   Source/OpenSim.Region.Framework/Scenes/SceneGraph.cs
//     (`DeleteSceneObject` 540 with its part-removal loop 590–595 and
//      `GetSceneObjectPart` 1279–1280: a deleted group's parts resolve to null)
//   Source/OpenSim.Region.Framework/Scenes/SceneObjectGroup.cs
//     (`DeleteGroupFromScene` 3014–3052, which sets `IsDeleted` at 3017, and
//      `LinkToGroup` 4257–4275: the group identity the deletion targets)
//   Source/OpenSim.Region.Framework/Scenes/DamageEntry.cs 22–53
//   Source/OpenSim.Region.Framework/Scenes/EventManager.cs
//     (`TriggerAvatarDamage` 2513–2525, `TriggerAvatarDamageApplied`
//      2527–2539, `TriggerAvatarKill` 2541–2556)
//   Source/Phlox.ScriptEngine/PhloxEngine.cs
//     (`OnDamageWaitMs` 1857, `OnAvatarDamage` 1871–1897, `OnAvatarDamageApplied`
//      1899–1911, the `AdjustDamage` hook 1932)
//   Source/OpenSim.Region.ClientStack.LindenUDP/LLClientView.cs
//     (`SendHealth` 3439–3445)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! One presence's health, the heal tick, and the one door damage lands through
//! (P5.82, Q572).
//!
//! The pin keeps three floats on the presence (`ScenePresence.cs` 391–393) and a
//! fourth that is not a field but the last value `SendHealth` carried (1316).
//! [`AvatarHealth`] is those four plus `m_invulnerable` (598), and the four rules
//! that read them: the `HealRate` clamp and its per-frame value (1035–1053), the
//! heal tick's two conditions and its send rule (1344–1358), the collision damage
//! batch's three formulas (5747–5795) and the door (5818–5855).
//!
//! The door is the only place health arithmetic happens. Every door that used to
//! do its own — the physics frame's collisions, `llAdjustDamage`, `llSetHealth`,
//! `llDamage` — builds a [`DamageEntry`] and comes through [`apply_damage`], so
//! the SL damage events have one place to hang off. The script bodies that call
//! it are P4.G8.11 (Q474) and P4.G18.3 (Q532), and the collision batch is fed by
//! the Phase 3 collision rows; this module is the state and the door they wait on.
//!
//! The two script events reach the pin's engine through [`DamageListener`], the
//! Ferroan shape of `EventManager.OnAvatarDamage` and `OnAvatarDamageApplied`
//! (`EventManager.cs` 2513, 2527) and of `PhloxEngine`' subscriptions to them
//! (`PhloxEngine.cs` 456–457). The pin's subscriber posts `on_damage` to every
//! LSL script on every worn attachment and waits, bounded by
//! [`ON_DAMAGE_WAIT_MS`], for those handlers to finish, so an `llAdjustDamage`
//! lands before the amount does; it skips the wait when the caller *is* the
//! script thread, because a synchronous syscall could never be waited on from
//! itself (1866–1869).
//!
//! Ferroan has no attachments (P2.13a–g are TODO) and no script-event bus, so
//! nothing installs a listener yet and the door runs with the pin's own
//! null-handler case: no event, no wait. [`DamageBatch`] is the shared view a
//! future delivery needs — the pin's `List<DamageEntry>` is one list the region
//! thread and the script handlers both hold, and a handler's adjustment is what
//! lands. [Q572's found entry](../../../docs/found/Q572.md) records that gap and
//! the rows that close it.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use ferroan_diag::{Kind, REGION_DAMAGE_BATCH, refuse};
use uuid::Uuid;

/// `DamageEntry.TYPE_IMPACT`: collisions, ground falls, `llSetDamage` prims
/// (`DamageEntry.cs` 25).
pub const TYPE_IMPACT: i32 = -1;
/// `DamageEntry.TYPE_GENERIC`: the default for scripted damage (`DamageEntry.cs`
/// 27).
pub const TYPE_GENERIC: i32 = 0;

/// `ScenePresence.m_health`'s default, 100 (`ScenePresence.cs` 391).
pub const HEALTH_DEFAULT: f32 = 100.0;
/// `ScenePresence.m_healRate`'s field default, 1 (`ScenePresence.cs` 392). The
/// constructor replaces it with 0.5 at 1243 before anything reads it.
pub const HEAL_RATE_FIELD_DEFAULT: f32 = 1.0;
/// `ScenePresence.m_healRatePerFrame`'s field default, 0.05 (`ScenePresence.cs`
/// 393), and the value the `HealRate` setter stores when the presence has no
/// scene yet (1047–1050).
pub const HEAL_RATE_PER_FRAME_DEFAULT: f32 = 0.05;
/// The rate the constructor sets, `HealRate = 0.5f` (`ScenePresence.cs` 1243).
pub const HEAL_RATE_CONSTRUCTOR: f32 = 0.5;
/// `PhloxEngine.OnDamageWaitMs` (`PhloxEngine.cs` 1857): how long the region
/// waits for every `on_damage` handler before the damage lands.
pub const ON_DAMAGE_WAIT_MS: u64 = 500;
/// The heal tick's send rule, `Math.Abs(Health - lastHealthSent) > 1.0`
/// (`ScenePresence.cs` 1353), and the door's announce rule, the same comparison
/// against the health the batch started from (5853).
pub const HEALTH_SEND_DELTA: f32 = 1.0;
/// The collision batch's speed threshold, `rvel < -5.0f` (`ScenePresence.cs`
/// 5765 and 5786). Relative speed is negative on approach.
pub const GROUND_RELATIVE_SPEED: f32 = -5.0;
/// The ground formula, `0.01f * rvel * rvel` (`ScenePresence.cs` 5767).
pub const GROUND_DAMAGE_FACTOR: f32 = 0.01;
/// The ordinary prim formula, `0.005f * rvel * rvel` (`ScenePresence.cs` 5788).
pub const PRIM_DAMAGE_FACTOR: f32 = 0.005;

/// `region.damage-batch`: entries one damage batch may hold.
///
/// Ferroan bound, reported through `ferroan-diag`. C#'s `ApplyDamage` takes a
/// `List<DamageEntry>` with no cap (`ScenePresence.cs` 5818). The only batches
/// the pin builds are the physics frame's — one entry per contact in
/// `CollisionEventUpdate.m_objCollisionList`, which `JoltScene._contactBufMax`
/// caps at 2048 before region init and at `[Jolt] ContactBufferMax` after — and
/// the scripted doors, which pass one entry. A region that configures
/// `[Jolt] ContactBufferMax` above this and landed a damaging contact on every
/// one of them would have its batch refused here and reported, and the damage
/// would not land.
pub const DAMAGE_BATCH: usize = 2048;

/// One pending damage against a presence (`DamageEntry.cs` 22–53).
///
/// `Amount` is the mutable one: `llAdjustDamage` inside `on_damage` rewrites it
/// through [`DamageBatch::adjust`]. `OriginalDamage` keeps what was asked and
/// never changes, and `final_damage` reports both (`PhloxEngine.cs` 1925–1932).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DamageEntry {
    /// The object that dealt it; [`Uuid::nil`] for the ground.
    pub source_object: Uuid,
    /// Its owner; [`Uuid::nil`] for the ground.
    pub source_owner: Uuid,
    /// Local id of the source, for `TriggerAvatarKill`'s killer argument; 0 for
    /// the ground.
    pub source_local_id: u32,
    /// What was asked for. Never changes.
    pub original_damage: f32,
    /// What will be (`on_damage`) or was (`final_damage`) applied.
    pub amount: f32,
    /// A `DAMAGE_TYPE_*` value: [`TYPE_IMPACT`] or [`TYPE_GENERIC`].
    pub damage_type: i32,
}

impl DamageEntry {
    /// The pin's constructor (`DamageEntry.cs` 42–50), which sets both amounts
    /// from the one value.
    pub fn new(
        source_object: Uuid,
        source_owner: Uuid,
        source_local_id: u32,
        amount: f32,
        damage_type: i32,
    ) -> Self {
        Self {
            source_object,
            source_owner,
            source_local_id,
            original_damage: amount,
            amount,
            damage_type,
        }
    }

    /// The ground's entry: `UUID.Zero` for the object and the owner, 0 for the
    /// local id (`ScenePresence.cs` 5761–5763 and `DamageEntry.cs` 29–34).
    pub fn ground(amount: f32) -> Self {
        Self::new(Uuid::nil(), Uuid::nil(), 0, amount, TYPE_IMPACT)
    }
}

/// One damage batch, as the pin's `List<DamageEntry>` is: one list the thread
/// that raised the damage and every `on_damage` handler both hold, so an
/// adjustment a handler writes is the amount that lands.
///
/// [`DamageBatch::adjust`] is the `AdjustDamage` hook `PhloxEngine.DamageDetectParams`
/// puts on an `on_damage` detect record (`PhloxEngine.cs` 1932) and leaves null
/// on a `final_damage` one. An index past the end writes nothing.
#[derive(Clone, Default)]
pub struct DamageBatch {
    entries: Arc<Mutex<Vec<DamageEntry>>>,
}

impl DamageBatch {
    /// A batch over `entries`.
    pub fn new(entries: Vec<DamageEntry>) -> Self {
        Self {
            entries: Arc::new(Mutex::new(entries)),
        }
    }

    /// How many entries the batch holds, the count `on_damage` and
    /// `final_damage` are posted with (`PhloxEngine.cs` 1882 and 1905).
    pub fn len(&self) -> usize {
        lock(&self.entries).len()
    }

    /// Whether the batch is empty, which the door returns on (5819–5820).
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The entry at `index`, or `None` past the end.
    pub fn get(&self, index: usize) -> Option<DamageEntry> {
        lock(&self.entries).get(index).copied()
    }

    /// Rewrite entry `index`'s amount: the `AdjustDamage` hook (1932). An index
    /// past the end does nothing, as the pin's null-conditional does.
    pub fn adjust(&self, index: usize, amount: f32) {
        if let Some(entry) = lock(&self.entries).get_mut(index) {
            entry.amount = amount;
        }
    }

    /// Every entry as it stands, in order: what the door lands and what
    /// `final_damage` reports.
    pub fn snapshot(&self) -> Vec<DamageEntry> {
        lock(&self.entries).clone()
    }
}

/// One presence's health and heal-rate state.
///
/// The five fields are `ScenePresence.cs` 391–393, 598 and 1316. `Health` is a
/// plain get and set with no clamp (1029–1033); the clamps live in the door and
/// in the heal tick, as they do in the pin.
#[derive(Clone, Copy, Debug)]
pub struct AvatarHealth {
    health: f32,
    heal_rate: f32,
    heal_rate_per_frame: f32,
    /// `lastHealthSent` (1316): the last value `SendHealth` carried. The door
    /// does not write it — only the heal tick does (1350, 1355) — so a scripted
    /// damage leaves it where the last heal left it, as the pin does.
    last_health_sent: f32,
    invulnerable: bool,
}

impl Default for AvatarHealth {
    /// A fresh presence's state before its constructor's `HealRate = 0.5f`
    /// (1243): the three field defaults at 391–393 and `m_invulnerable = true`
    /// at 598.
    fn default() -> Self {
        Self {
            health: HEALTH_DEFAULT,
            heal_rate: HEAL_RATE_FIELD_DEFAULT,
            heal_rate_per_frame: HEAL_RATE_PER_FRAME_DEFAULT,
            last_health_sent: 0.0,
            invulnerable: true,
        }
    }
}

impl AvatarHealth {
    /// A presence built with `frame_time` as its `Scene.FrameTime`.
    ///
    /// The constructor sets `m_scene` first (1182) and then `HealRate = 0.5f`
    /// (1243), so the setter's `Scene != null` branch runs and the per-frame
    /// value is `0.5 * FrameTime` (1047–1048), not the 0.05 field default.
    pub fn new(frame_time: f32) -> Self {
        let mut health = Self::default();
        health.set_heal_rate(HEAL_RATE_CONSTRUCTOR, Some(frame_time));
        health
    }

    /// `Health`'s getter (1030).
    pub fn health(&self) -> f32 {
        self.health
    }

    /// `Health`'s setter (1032): a plain store, no clamp.
    pub fn set_health(&mut self, value: f32) {
        self.health = value;
    }

    /// `HealRate`'s getter (1037).
    pub fn heal_rate(&self) -> f32 {
        self.heal_rate
    }

    /// `m_healRatePerFrame`, the per-frame value the heal tick adds (393, 1048).
    pub fn heal_rate_per_frame(&self) -> f32 {
        self.heal_rate_per_frame
    }

    /// `lastHealthSent` (1316).
    pub fn last_health_sent(&self) -> f32 {
        self.last_health_sent
    }

    /// `HealRate`'s setter (1038–1051): clamp above 100 to 100, `value <= 0` to
    /// 0, otherwise the value, then the per-frame value.
    ///
    /// `frame_time` is `Scene.FrameTime`; `None` is the pin's `Scene == null`
    /// branch (1049–1050), which stores 0.05 whatever the rate is.
    // The two tests are kept as the pin writes them rather than as `clamp`, which
    // would leave a `-0.0` rate signed where the pin's `<= 0` makes it `0.0`.
    #[allow(clippy::manual_clamp)]
    pub fn set_heal_rate(&mut self, value: f32, frame_time: Option<f32>) {
        // 1040–1045. The two comparisons are the pin's, so a NaN rate stays NaN
        // here as it does there: `NaN > 100.0f` and `NaN <= 0.0` are both false.
        let mut rate = value;
        if rate > 100.0 {
            rate = 100.0;
        }
        if rate <= 0.0 {
            rate = 0.0;
        }
        self.heal_rate = rate;
        self.heal_rate_per_frame = match frame_time {
            Some(frame_time) => self.heal_rate * frame_time,
            None => HEAL_RATE_PER_FRAME_DEFAULT,
        };
    }

    /// `Invulnerable`'s getter (607).
    pub fn invulnerable(&self) -> bool {
        self.invulnerable
    }

    /// `Invulnerable`'s setter (601–606): store the flag, and heal a presence
    /// made invulnerable back to 100 when its health is not already 100.
    pub fn set_invulnerable(&mut self, value: bool) {
        self.invulnerable = value;
        if value && self.health != HEALTH_DEFAULT {
            self.health = HEALTH_DEFAULT;
        }
    }

    /// The heal tick, `RegionHeartbeatEnd`'s second half (`ScenePresence.cs`
    /// 1344–1358). The caller runs it only for a root: the method returns early
    /// on `IsChildAgent` (1320–1321), before the animation counter and before
    /// this block.
    ///
    /// The answer is the health to hand `SendHealth`, or `None` when the tick
    /// sends nothing: the rate per frame is zero, or health is already 100, or
    /// the change since the last send is not past 1.0. A tick that clamps at 100
    /// always sends (1347–1352); otherwise only a change past
    /// [`HEALTH_SEND_DELTA`] does (1353–1357).
    ///
    /// Health is not clamped below zero here. A presence the door killed sits at
    /// 0 and keeps healing, as the pin does: nothing in this block tests for
    /// death.
    pub fn heal_tick(&mut self) -> Option<f32> {
        // 1344. Both comparisons are the pin's; `!=` on a float is true for NaN,
        // which is what the pin does with a NaN health.
        #[allow(clippy::float_cmp)]
        let runs = self.heal_rate_per_frame != 0.0 && self.health != HEALTH_DEFAULT;
        if !runs {
            return None;
        }
        self.health += self.heal_rate_per_frame;
        if self.health > HEALTH_DEFAULT {
            // 1347–1352: the clamp sends whatever the change was.
            self.health = HEALTH_DEFAULT;
            self.last_health_sent = self.health;
            Some(self.health)
        } else if (self.health - self.last_health_sent).abs() > HEALTH_SEND_DELTA {
            // 1353–1357.
            self.last_health_sent = self.health;
            Some(self.health)
        } else {
            None
        }
    }
}

/// `ScenePresence.setHealthWithUpdate` (5799–5803): store the health and tell
/// the client. No clamp, and the pin's callers clamp first where they mean to
/// (`osCauseHealing`'s `Math.Min(100f, ...)`, `osSetHealth`'s
/// `Math.Clamp(health, 1f, 100f)`, `CombatModule.cs` 150's revive at 100).
///
/// The answer is the health to hand `SendHealth`.
pub fn set_health_with_update(health: &mut AvatarHealth, value: f32) -> f32 {
    health.set_health(value);
    health.health()
}

/// What a delivery posted, and the completion the door bounds.
///
/// `PhloxEngine.OnAvatarDamage` builds its `CountdownEvent(1)` at 1880, adds one
/// count per posted handler (1884), signals one per handler that finished and one
/// per post that was dropped (1885–1886), signals the initial count at 1887 and
/// then waits at 1888. The delivery here does all of that except the wait, which
/// [`apply_damage`] runs, so the bound and the script-thread skip sit with the
/// door that asked for them.
#[derive(Clone)]
pub struct DamagePosted {
    posted: usize,
    done: Option<DamageDone>,
}

impl DamagePosted {
    /// Nothing posted: the pin's `handler == null` return (`EventManager.cs`
    /// 2515) and its `posted > 0` test (1888) both skip the wait.
    pub fn none() -> Self {
        Self {
            posted: 0,
            done: None,
        }
    }

    /// A delivery that posted `posted` handlers on `done`.
    pub fn new(posted: usize, done: DamageDone) -> Self {
        Self {
            posted,
            done: Some(done),
        }
    }

    /// How many handlers were posted.
    pub fn posted(&self) -> usize {
        self.posted
    }

    /// The completion to bound, when one was posted.
    pub fn done(&self) -> Option<&DamageDone> {
        self.done.as_ref()
    }
}

/// `PhloxEngine`'s `CountdownEvent(1)` (1880–1903), as a completion counter.
///
/// One count starts it, [`DamageDone::add_count`] adds one per posted handler and
/// [`DamageDone::signal`] takes one off per handler that finished or whose post
/// was dropped. The counter reaches zero when every handler has answered.
#[derive(Clone)]
pub struct DamageDone {
    inner: Arc<Done>,
}

struct Done {
    remaining: AtomicUsize,
    /// Held only while a waiter tests the count, so a signal that takes it to
    /// zero cannot slip between the test and the wait.
    gate: Mutex<()>,
    woke: Condvar,
}

impl Default for DamageDone {
    fn default() -> Self {
        Self::new()
    }
}

impl DamageDone {
    /// A counter at one, the door's own count (`PhloxEngine.cs` 1880).
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Done {
                remaining: AtomicUsize::new(1),
                gate: Mutex::new(()),
                woke: Condvar::new(),
            }),
        }
    }

    /// `CountdownEvent.AddCount` (1884): one more handler to wait for.
    pub fn add_count(&self) {
        self.inner.remaining.fetch_add(1, Ordering::AcqRel);
    }

    /// `CountdownEvent.Signal` (1885–1887): one handler finished, or its post was
    /// dropped.
    pub fn signal(&self) {
        let _gate = lock(&self.inner.gate);
        // One signal per `add_count` and one for the initial count, so this never
        // runs past zero; the compare-exchange saturates anyway rather than
        // wrapping a count the timeout warning would then report.
        let mut held = self.inner.remaining.load(Ordering::Acquire);
        loop {
            let next = held.saturating_sub(1);
            match self.inner.remaining.compare_exchange_weak(
                held,
                next,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => break,
                Err(current) => held = current,
            }
        }
        if self.inner.remaining.load(Ordering::Acquire) == 0 {
            self.inner.woke.notify_all();
        }
    }

    /// `CountdownEvent.Wait(timeout)` (1888): true when every handler finished
    /// inside the bound.
    pub fn wait(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut gate = lock(&self.inner.gate);
        loop {
            if self.inner.remaining.load(Ordering::Acquire) == 0 {
                return true;
            }
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            let (held_gate, _timeout) = self
                .inner
                .woke
                .wait_timeout(gate, deadline - now)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            gate = held_gate;
        }
    }

    /// `CountdownEvent.CurrentCount` (1890), what the pin's timeout warning
    /// names: the handlers still running past the bound.
    pub fn current_count(&self) -> usize {
        self.inner.remaining.load(Ordering::Acquire)
    }
}

fn lock<T>(held: &Mutex<T>) -> MutexGuard<'_, T> {
    held.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The three triggers `EventManager` raises for damage, and the shape of its one
/// subscriber.
///
/// `EventManager.cs` 2513, 2527 and 2541 raise `OnAvatarDamage`,
/// `OnAvatarDamageApplied` and `OnAvatarKilled`; `PhloxEngine.cs` 455–457
/// subscribes to all three. Each trigger walks its invocation list and logs a
/// handler that threw, then carries on (2517–2524, 2531–2538, 2545–2554), so a
/// delivery that fails leaves the damage landing. The port keeps that promise:
/// [`apply_damage`] catches a listener that panics at each of its three raises,
/// logs it and carries on, because an uncaught panic would unwind the frame
/// thread out of `answer()` and stop the region.
pub trait DamageListener: Send + Sync {
    /// `TriggerAvatarDamage` (2513) → `PhloxEngine.OnAvatarDamage` (1871–1897).
    ///
    /// Post `on_damage` to every LSL script on every worn attachment and answer
    /// with what was posted. `batch` is the shared view: a handler that adjusts
    /// it writes the entry the amount lands from.
    fn avatar_damage(&self, agent: Uuid, batch: &DamageBatch) -> DamagePosted;

    /// `TriggerAvatarDamageApplied` (2527) → `PhloxEngine.OnAvatarDamageApplied`
    /// (1899–1911). `final_damage`, to the same scripts, not waited on.
    fn avatar_damage_applied(&self, agent: Uuid, batch: &DamageBatch);

    /// `TriggerAvatarKill` (2541): the killer object's local id and the presence
    /// that died. The pin's subscriber posts `on_death` with no arguments and
    /// does not forward the killer (`PhloxEngine.cs` 1834–1851).
    fn avatar_kill(&self, killer_local_id: u32, agent: Uuid);
}

/// What [`apply_damage`] needs from the scene besides the state and the batch.
pub struct Door<'a> {
    /// The presence the damage lands on.
    pub agent: Uuid,
    /// `IsViewerUIGod` (`ScenePresence.cs` 125), the presence's own flag.
    pub viewer_god: bool,
    /// The installed delivery, or `None` for the pin's null-handler case.
    pub listener: Option<&'a dyn DamageListener>,
    /// `canWait` (`PhloxEngine.cs` 1877): false when the caller *is* the script
    /// thread, because a synchronous syscall could never be waited on from
    /// itself. `llDamage` and `llSetHealth` are async syscalls for that reason.
    pub may_wait: bool,
}

/// What the door did, and what its caller must show the viewer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DamageOutcome {
    /// The health to hand `SendHealth` (`LLClientView.cs` 3439–3445), or `None`
    /// when the announce rule leaves it silent.
    pub send: Option<f32>,
    /// `TriggerAvatarKill`'s killer local id, when the presence died. The ground
    /// entry's 0 never becomes it (5833–5834).
    pub kill: Option<u32>,
    /// Whether health reached 0 and was clamped there (5840–5843).
    pub dead: bool,
}

/// One trigger's delivery, caught the way `EventManager` catches a delegate
/// that threw: the trigger logs the failure and carries on, so a delivery that
/// fails neither stops the door nor fails the subscriber that installed it
/// (`EventManager.cs` 2517–2524, 2531–2538, 2545–2554; the pin's one subscriber
/// wraps its own posting loop in one more, `PhloxEngine.cs` 1874–1890). Rust
/// hands the seam no exception, so the listener's panic is the handler that
/// threw. `None` answers a delivery that threw, and the door carries on with
/// the batch as it stands — what the pin's bound lands too (1888–1890).
///
/// Asserting unwind safety is sound at the door's three sites: the listener
/// never holds [`AvatarHealth`] — the door keeps it out of the delivery's
/// hands — and [`DamageBatch`]'s entries adjust one at a time under its mutex,
/// whose poison [`lock`] recovers, so a panic leaves the batch adjusted exactly
/// as far as it got and no other state the landing reads.
fn caught<T>(trigger: &str, agent: Uuid, deliver: impl FnOnce() -> T) -> Option<T> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(deliver)) {
        Ok(value) => Some(value),
        Err(thrown) => {
            let detail = thrown
                .downcast_ref::<&'static str>()
                .map(|message| (*message).to_owned())
                .or_else(|| thrown.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "a payload with no string message".to_owned());
            tracing::error!(
                "ferroan-scene: the {trigger} delivery for {agent} threw ({detail}); \
                 continuing, as the pin's trigger logs a delegate that failed"
            );
            None
        }
    }
}

/// `ScenePresence.ApplyDamage(List<DamageEntry>, bool)` (5818–5855): the one
/// door.
///
/// In the pin's order (5810–5813's comment and the body): the guard, `on_damage`
/// with its bounded wait, the adjusted amounts landing, the clamp to 0..100,
/// `final_damage`, then death with `TriggerAvatarKill` exactly once, or the
/// announce rule.
///
/// The answer is `None` when the pin returns without doing anything: an empty
/// batch (5819–5820), a batch past [`DAMAGE_BATCH`] (a Ferroan bound, reported as
/// `region.damage-batch`), or the guard (5822–5823), a god or an invulnerable
/// presence taking nothing.
pub fn apply_damage(
    health: &mut AvatarHealth,
    door: Door<'_>,
    batch: &DamageBatch,
    announce: bool,
) -> Option<DamageOutcome> {
    if batch.is_empty() {
        return None;
    }
    if batch.len() > DAMAGE_BATCH {
        refuse(
            REGION_DAMAGE_BATCH,
            Kind::Hard,
            DAMAGE_BATCH as u64,
            batch.len() as u64,
            "damage",
        );
        return None;
    }
    if health.invulnerable || door.viewer_god {
        return None;
    }

    // 5826: on_damage sees the batch and may adjust it. The wait is the bound the
    // pin runs at 1888, held here so the door that asked for it owns the timeout;
    // a delivery that posted nothing skips it, as `posted > 0` does. A delivery
    // that threw is logged and answers nothing, so its wait is skipped too: the
    // pin's catch (2519–2523, and the subscriber's own 1874–1890) leaves the
    // landing to run as the batch stands.
    let posted = match door.listener {
        Some(listener) => caught("on_damage", door.agent, || {
            listener.avatar_damage(door.agent, batch)
        })
        .unwrap_or_else(DamagePosted::none),
        None => DamagePosted::none(),
    };
    if posted.posted() > 0
        && door.may_wait
        && let Some(done) = posted.done()
        && !done.wait(Duration::from_millis(ON_DAMAGE_WAIT_MS))
    {
        // The pin's warning (1889–1890): the batch lands as adjusted so far,
        // and the handlers still running keep their adjustments.
        tracing::warn!(
            "ferroan-scene: on_damage for {agent}: {still} handler(s) still running \
             after {wait} ms; applying the batch as adjusted so far",
            agent = door.agent,
            still = done.current_count(),
            wait = ON_DAMAGE_WAIT_MS,
        );
    }

    // 5829–5837: the adjusted amounts land. The killer is the last entry whose
    // local id is not the ground's and that left health at or below zero, so a
    // ground entry after a prim entry does not take the killer away.
    let entries = batch.snapshot();
    let start_health = health.health();
    let mut killer_local_id = 0_u32;
    for entry in &entries {
        health.set_health(health.health() - entry.amount);
        if health.health() <= 0.0 && entry.source_local_id != 0 {
            killer_local_id = entry.source_local_id;
        }
    }

    // 5839–5843: the clamp and the death test. Health above 100 comes from a
    // negative amount (a heal through the door), and 0 or below is death.
    if health.health() > HEALTH_DEFAULT {
        health.set_health(HEALTH_DEFAULT);
    }
    let dead = health.health() <= 0.0;
    if dead {
        health.set_health(0.0);
    }

    // 5845: final_damage sees what landed. Not waited on (1903–1911), and its
    // detect records carry no adjust hook (1932). A delivery that threw is
    // logged, and the death test below still runs (2531–2538).
    if let Some(listener) = door.listener {
        let _ = caught("final_damage", door.agent, || {
            listener.avatar_damage_applied(door.agent, batch)
        });
    }

    if dead {
        // 5847–5851: tell the client, fire the kill and return. The kill fires
        // here and nowhere else, so one death fires it once; a second batch that
        // leaves the presence at or below zero fires it again, because the pin
        // fires it from the door and not from a one-shot. A delivery that threw
        // is logged, and the answer below and the `SendHealth` the frame queues
        // after the door return still happen (2545–2554).
        if let Some(listener) = door.listener {
            let _ = caught("on_death", door.agent, || {
                listener.avatar_kill(killer_local_id, door.agent)
            });
        }
        return Some(DamageOutcome {
            send: Some(health.health()),
            kill: Some(killer_local_id),
            dead: true,
        });
    }

    // 5853–5854: the announce rule. Scripted damage always announces; the
    // collision path announces only past 1.0, its rule against per-frame spam.
    let send = if announce || (health.health() - start_health).abs() > HEALTH_SEND_DELTA {
        Some(health.health())
    } else {
        None
    };
    Some(DamageOutcome {
        send,
        kill: None,
        dead: false,
    })
}

/// One injected contact, as `CollisionEventUpdate.m_objCollisionList` holds it
/// (`PhysicsActor.cs` 116–133): the local id, `0` for the ground, and the pair's
/// relative speed, negative on approach.
///
/// The pin's input is a dictionary keyed by the local id, so one entry per local
/// id; Ferroan's caller hands the batch builder that list in order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Contact {
    /// The struck local id, 0 for the ground.
    pub local_id: u32,
    /// `ContactPoint.RelativeSpeed`.
    pub relative_speed: f32,
}

/// What the part lookup answers for a non-zero local id: the five fields the
/// collision batch reads off `Scene.GetSceneObjectPart(localid)` and its group
/// (`ScenePresence.cs` 5770–5793).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ContactPart {
    /// `part.UUID`, the entry's source object.
    pub uuid: Uuid,
    /// `part.OwnerID`, the entry's source owner.
    pub owner: Uuid,
    /// `localid`, the entry's source local id.
    pub local_id: u32,
    /// `part.ParentGroup.Damage`: a `llSetDamage` prim's group damage, 0 for an
    /// ordinary prim.
    pub damage: f32,
    /// `part.ParentGroup.IsVolumeDetect`: a detector takes nothing and is not
    /// deleted.
    pub volume_detect: bool,
    /// `part.ParentGroup.RootPart.LocalId`: the group's root, which is the
    /// identity `DeleteSceneObject` targets (`ScenePresence.cs` 5780 deletes
    /// `part.ParentGroup`, and every part of one group shares it). A standalone
    /// prim is its own root. The batch uses it to tell the parts of one deleted
    /// linkset apart from another group's parts (5775–5780: the first contact
    /// with a damage-bearing group deletes the whole group, and a later contact
    /// with another of its parts resolves to null).
    pub root_local_id: u32,
}

/// The batch one frame's contacts make, and the roots it deletes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CollisionBatch {
    /// The entries, in contact order, every one [`TYPE_IMPACT`].
    pub entries: Vec<DamageEntry>,
    /// The roots of the groups the batch deletes
    /// (`part.ParentGroup.Scene.DeleteSceneObject(part.ParentGroup, false)`,
    /// `ScenePresence.cs` 5780): the damage-bearing prims' groups only, each
    /// once, in the order the batch first deleted them. A standalone prim's
    /// group is its own root, so its entry is the prim's local id; a linkset's
    /// is the root part's, whatever part the contact struck.
    pub deleted: Vec<u32>,
}

/// One entry into the collision batch, or counted against the cap once the batch
/// is full.
///
/// [`DAMAGE_BATCH`] is charged here and not only at the door: 5794 hands the door
/// one list and the door turns a list past the cap away whole, so a batch grown to
/// that length is a batch refused and the allocation buys nothing. Past the cap the
/// entry is counted and not stored, so the walk still visits every contact as the
/// pin's does and the readout carries the count the batch would have had.
fn charge(batch: &mut CollisionBatch, over: &mut usize, entry: DamageEntry, deleted: Option<u32>) {
    if batch.entries.len() < DAMAGE_BATCH {
        batch.entries.push(entry);
        if let Some(deleted) = deleted {
            batch.deleted.push(deleted);
        }
    } else {
        *over += 1;
    }
}

/// `ScenePresence.PhysicsCollisionUpdate`'s damage half (5747–5795), with the
/// protected-avatar branch (5748) before it.
///
/// The answer is `None` when the pin returns without building a batch: a god or
/// an invulnerable presence takes nothing and no contact becomes an entry, so no
/// damage-bearing prim is deleted either, an empty contact set has nothing to
/// build (5754), and a contact set that would carry more than
/// [`DAMAGE_BATCH`] entries is refused whole here rather than grown to a length
/// the door would turn away (`region.damage-batch`).
///
/// Three formulas, all [`TYPE_IMPACT`]:
///
/// - the ground (local id 0) past −5 m/s at `0.01 · rvel²` (5761–5768);
/// - a damage-bearing prim, which deals its group damage and deletes its group
///   whatever the relative speed is (5775–5780);
/// - an ordinary prim past −5 m/s at `0.005 · rvel²` (5782–5789).
///
/// `part` answers what `Scene.GetSceneObjectPart` would: `None` for a local id
/// the scene does not hold, which contributes nothing (5773). The pin's lookup
/// is live, and a contact with a part whose group an earlier contact in the same
/// batch deleted resolves to `null` (5780 deletes the group, `SceneGraph.cs`
/// 590–595 removes every part of it and 1279–1280 refuses a deleted group), so
/// a damage-bearing linkset struck at two parts in one frame deals its damage
/// once. This builder's `part` is a static snapshot, so it models the deletion
/// itself: it remembers the roots [`CollisionBatch::deleted`] names and skips a
/// contact whose part belongs to one of them, exactly as the pin's lookup skips
/// it.
pub fn collision_damage(
    health: &AvatarHealth,
    viewer_god: bool,
    contacts: &[Contact],
    part: impl Fn(u32) -> Option<ContactPart>,
) -> Option<CollisionBatch> {
    // 5748: the branch runs before the batch, as P3.18c records.
    if health.invulnerable || viewer_god {
        return None;
    }
    // 5754: `if (coldata.Count > 0)`.
    if contacts.is_empty() {
        return None;
    }
    let mut batch = CollisionBatch::default();
    let mut over = 0_usize;
    // The roots of the groups this batch has deleted so far, in the order it
    // deleted them. The pin deletes a damage-bearing group synchronously inside
    // the walk (5778–5780), before the batch reaches the door, so a group is
    // marked here whether or not its entry was stored: a batch past
    // [`DAMAGE_BATCH`] is refused whole below, and the pin's walk had already
    // deleted the group by then.
    let mut deleted_groups: Vec<u32> = Vec::new();
    for contact in contacts {
        if contact.local_id == 0 {
            // 5761–5768: 0 is the ground.
            let rvel = contact.relative_speed;
            if rvel < GROUND_RELATIVE_SPEED {
                charge(
                    &mut batch,
                    &mut over,
                    DamageEntry::ground(GROUND_DAMAGE_FACTOR * rvel * rvel),
                    None,
                );
            }
        } else if let Some(info) = part(contact.local_id) {
            // The pin's lookup answers null for a part whose group this batch
            // already deleted (SceneGraph.cs 590–595, 1279–1280), and a null
            // part contributes nothing at all (5773).
            if deleted_groups.contains(&info.root_local_id) {
                continue;
            }
            // 5771–5773: a part the scene holds and that is not a detector.
            if !info.volume_detect {
                if info.damage > 0.0 {
                    // 5775–5780: something with damage. It deals its group damage
                    // at any relative speed and dies on contact. The deletion is
                    // the pin's and synchronous with the walk, and it targets the
                    // group: the root's local id is the group's identity.
                    deleted_groups.push(info.root_local_id);
                    charge(
                        &mut batch,
                        &mut over,
                        DamageEntry::new(
                            info.uuid,
                            info.owner,
                            info.local_id,
                            info.damage,
                            TYPE_IMPACT,
                        ),
                        Some(info.root_local_id),
                    );
                } else {
                    // 5782–5789: an ordinary prim.
                    let rvel = contact.relative_speed;
                    if rvel < GROUND_RELATIVE_SPEED {
                        charge(
                            &mut batch,
                            &mut over,
                            DamageEntry::new(
                                info.uuid,
                                info.owner,
                                info.local_id,
                                PRIM_DAMAGE_FACTOR * rvel * rvel,
                                TYPE_IMPACT,
                            ),
                            None,
                        );
                    }
                }
            }
        }
    }
    if over > 0 {
        refuse(
            REGION_DAMAGE_BATCH,
            Kind::Hard,
            DAMAGE_BATCH as u64,
            (DAMAGE_BATCH + over) as u64,
            "damage",
        );
        return None;
    }
    // 5794–5795: `if (batch != null) ApplyDamage(batch, false)`. The collision
    // path never announces; the announce rule is the door's.
    if batch.entries.is_empty() {
        None
    } else {
        Some(batch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE: u128 = 0x5000_0000_0000_0000_0000_0000_0000_0001;
    const OWNER: u128 = 0x6000_0000_0000_0000_0000_0000_0000_0002;

    fn part(damage: f32, volume_detect: bool) -> ContactPart {
        ContactPart {
            uuid: Uuid::from_u128(SOURCE),
            owner: Uuid::from_u128(OWNER),
            local_id: 77,
            damage,
            volume_detect,
            // A standalone prim is its own root.
            root_local_id: 77,
        }
    }

    fn vulnerable() -> AvatarHealth {
        let mut health = AvatarHealth::new(1.0);
        health.set_invulnerable(false);
        health
    }

    fn door(agent: Uuid, viewer_god: bool, listener: Option<&dyn DamageListener>) -> Door<'_> {
        Door {
            agent,
            viewer_god,
            listener,
            may_wait: true,
        }
    }

    #[test]
    fn a_fresh_presence_carries_the_pins_defaults() {
        // 391–393 and 1243: the constructor's `HealRate = 0.5f` runs with a
        // scene, so the per-frame value is 0.5 * FrameTime and not 0.05.
        let health = AvatarHealth::new(0.0909);
        assert_eq!(health.health(), 100.0);
        assert_eq!(health.heal_rate(), 0.5);
        assert_eq!(health.heal_rate_per_frame(), 0.5 * 0.0909);
        assert_eq!(health.last_health_sent(), 0.0);
        // 598: invulnerable by default, so the door takes nothing until the land
        // row clears it.
        assert!(health.invulnerable());
        let bare = AvatarHealth::default();
        assert_eq!(bare.health(), HEALTH_DEFAULT);
        assert_eq!(bare.heal_rate(), HEAL_RATE_FIELD_DEFAULT);
        assert_eq!(bare.heal_rate_per_frame(), HEAL_RATE_PER_FRAME_DEFAULT);
    }

    #[test]
    fn the_heal_rate_clamps_the_way_the_pin_clamps() {
        // 1040–1045.
        let mut health = AvatarHealth::default();
        for (value, want) in [
            (150.0_f32, 100.0_f32),
            (100.0, 100.0),
            (0.5, 0.5),
            (0.0, 0.0),
            (-1.0, 0.0),
            (f32::NEG_INFINITY, 0.0),
        ] {
            health.set_heal_rate(value, Some(0.1));
            assert_eq!(health.heal_rate(), want, "rate {value}");
            assert_eq!(
                health.heal_rate_per_frame(),
                want * 0.1,
                "per frame {value}"
            );
        }
        // A NaN rate stays NaN: both of the pin's comparisons are false for it.
        health.set_heal_rate(f32::NAN, Some(0.1));
        assert!(health.heal_rate().is_nan());
        assert!(health.heal_rate_per_frame().is_nan());
        // 1049–1050: no scene, so 0.05 whatever the rate is.
        health.set_heal_rate(2.0, None);
        assert_eq!(health.heal_rate_per_frame(), HEAL_RATE_PER_FRAME_DEFAULT);
    }

    #[test]
    fn the_heal_tick_sends_on_the_clamp_and_past_one() {
        // 1344–1352. A per-frame value of 0.5 from health 99.8 lands past 100, so
        // the tick clamps, stores the clamped value as the last sent one and sends
        // it. Health 100 then sends nothing more (1344).
        let mut health = AvatarHealth::new(1.0);
        health.set_health(99.8);
        assert_eq!(health.heal_tick(), Some(100.0));
        assert_eq!(health.health(), 100.0);
        assert_eq!(health.last_health_sent(), 100.0);
        assert_eq!(health.heal_tick(), None);

        // 1353–1357. `lastHealthSent` starts at 0 (1316), so the first tick's
        // change is past 1.0 and sends; the ticks after it change by the per-frame
        // value alone and send nothing until the change passes 1.0 again. The
        // frame time is a power of two so the three values are exact in `f32`.
        let mut health = AvatarHealth::new(0.25);
        assert_eq!(health.heal_rate_per_frame(), 0.125);
        health.set_health(99.0);
        assert_eq!(health.heal_tick(), Some(99.125));
        assert_eq!(health.last_health_sent(), 99.125);
        assert_eq!(health.heal_tick(), None);
        assert_eq!(health.health(), 99.25);
        assert_eq!(health.last_health_sent(), 99.125);
    }

    #[test]
    fn the_heal_tick_stops_at_its_two_conditions() {
        // 1344: a zero rate per frame, or health already 100, does nothing.
        let mut health = AvatarHealth::new(1.0);
        health.set_heal_rate(0.0, Some(1.0));
        health.set_health(50.0);
        assert_eq!(health.heal_tick(), None);
        assert_eq!(health.health(), 50.0);

        let mut health = AvatarHealth::new(1.0);
        health.set_health(100.0);
        assert_eq!(health.heal_tick(), None);

        // A dead presence keeps healing: nothing in the block tests for death, and
        // a change of 0.5 over `lastHealthSent` 0 is not past 1.0, so it heals and
        // stays silent (1353).
        let mut health = AvatarHealth::new(1.0);
        health.set_health(0.0);
        assert_eq!(health.heal_tick(), None);
        assert_eq!(health.health(), 0.5);
    }

    #[test]
    fn making_a_presence_invulnerable_heals_it() {
        // 601–606.
        let mut health = AvatarHealth::new(1.0);
        health.set_health(40.0);
        health.set_invulnerable(true);
        assert_eq!(health.health(), 100.0);
        health.set_invulnerable(false);
        assert!(!health.invulnerable());
        assert_eq!(health.health(), 100.0);
    }

    #[test]
    fn the_collision_batch_takes_the_three_formulas() {
        // The pin's default is invulnerable (598), so the batch builder needs a
        // presence the land row has cleared.
        let health = vulnerable();
        // The ground past -5 m/s: 0.01 * 10 * 10 = 1.
        let batch = collision_damage(
            &health,
            false,
            &[Contact {
                local_id: 0,
                relative_speed: -10.0,
            }],
            |_| None,
        )
        .expect("ground batch");
        assert_eq!(batch.entries.len(), 1);
        // `0.01f * -10f * -10f` in `f32`, left to right as the pin writes it
        // (5767), is 0.99999994 and not 1. The pin's own test allows three digits
        // for the same reason (`DamageDoorTests.cs` 71, `Assert.Equal(99f, sp.Health, 3)`).
        // The oracle comparison at the pin reads the bits, not this tolerance.
        assert!((batch.entries[0].original_damage - 1.0).abs() < 1e-6);
        assert!((batch.entries[0].amount - 1.0).abs() < 1e-6);
        assert_eq!(batch.entries[0].damage_type, TYPE_IMPACT);
        assert_eq!(batch.entries[0].source_local_id, 0);
        assert_eq!(batch.entries[0].source_object, Uuid::nil());
        assert_eq!(batch.entries[0].source_owner, Uuid::nil());
        assert!(batch.deleted.is_empty());

        // At -5 and above: nothing (5765, `rvel < -5.0f`).
        for speed in [-5.0_f32, -4.999, 0.0, 3.0] {
            assert!(
                collision_damage(
                    &health,
                    false,
                    &[Contact {
                        local_id: 0,
                        relative_speed: speed,
                    }],
                    |_| None,
                )
                .is_none(),
                "ground at {speed}"
            );
        }

        // An ordinary prim: 0.005 * 10 * 10 = 0.5.
        let batch = collision_damage(
            &health,
            false,
            &[Contact {
                local_id: 77,
                relative_speed: -10.0,
            }],
            |_| Some(part(0.0, false)),
        )
        .expect("prim batch");
        assert!(
            (batch.entries[0].amount - 0.5).abs() < 1e-6,
            "got {}",
            batch.entries[0].amount
        );
        assert_eq!(batch.entries[0].source_local_id, 77);
        assert_eq!(batch.entries[0].source_object, Uuid::from_u128(SOURCE));
        assert_eq!(batch.entries[0].source_owner, Uuid::from_u128(OWNER));
        assert!(batch.deleted.is_empty());

        // A damage-bearing prim deals its group damage at any speed and dies.
        let batch = collision_damage(
            &health,
            false,
            &[Contact {
                local_id: 77,
                relative_speed: 0.0,
            }],
            |_| Some(part(10.0, false)),
        )
        .expect("damage prim batch");
        assert_eq!(batch.entries[0].amount, 10.0);
        assert_eq!(batch.deleted, vec![77]);

        // Both at once, in contact order.
        let batch = collision_damage(
            &health,
            false,
            &[
                Contact {
                    local_id: 0,
                    relative_speed: -10.0,
                },
                Contact {
                    local_id: 77,
                    relative_speed: -10.0,
                },
            ],
            |_| Some(part(0.0, false)),
        )
        .expect("two entries");
        assert_eq!(batch.entries.len(), 2);
        assert_eq!(batch.entries[0].source_local_id, 0);
        assert_eq!(batch.entries[1].source_local_id, 77);
    }

    #[test]
    fn a_linkset_struck_at_two_parts_in_one_frame_deals_its_damage_once() {
        // The pin's first damage contact deletes the group synchronously
        // (5778–5780), which removes every part of it from the scene's part
        // table (`SceneGraph.cs` 590–595) and marks the group `IsDeleted`
        // (`SceneObjectGroup.cs` 3017), so a later contact with another of its
        // parts resolves to null (`SceneGraph.cs` 1279–1280) and adds nothing.
        // The replay's `two-parts-one-group` case records that against the pin;
        // this pins the same shapes without the recording.
        let health = vulnerable();
        let link_part = |local_id: u32| ContactPart {
            uuid: Uuid::from_u128(SOURCE),
            owner: Uuid::from_u128(OWNER),
            local_id,
            damage: 25.0,
            volume_detect: false,
            // One linkset: both parts share the root 720011.
            root_local_id: 720011,
        };
        let table =
            |local_id: u32| (local_id == 720011 || local_id == 720013).then(|| link_part(local_id));

        // The root struck first: one entry, for the root, at the group damage,
        // and the group deleted once by its root.
        let batch = collision_damage(
            &health,
            false,
            &[
                Contact {
                    local_id: 720011,
                    relative_speed: -1.0,
                },
                Contact {
                    local_id: 720013,
                    relative_speed: -1.0,
                },
            ],
            table,
        )
        .expect("the linkset batch");
        assert_eq!(batch.entries.len(), 1);
        assert_eq!(batch.entries[0].source_local_id, 720011);
        assert_eq!(batch.entries[0].amount, 25.0);
        assert_eq!(batch.deleted, vec![720011]);

        // The child struck first: the entry carries the struck part's local id
        // (5775 takes `localid`, the contact's), and the deletion is still the
        // group's root, not the struck part.
        let batch = collision_damage(
            &health,
            false,
            &[
                Contact {
                    local_id: 720013,
                    relative_speed: -1.0,
                },
                Contact {
                    local_id: 720011,
                    relative_speed: -1.0,
                },
            ],
            table,
        )
        .expect("the child-first linkset batch");
        assert_eq!(batch.entries.len(), 1);
        assert_eq!(batch.entries[0].source_local_id, 720013);
        assert_eq!(batch.deleted, vec![720011]);

        // Two damage-bearing parts of two different groups deal twice, and the
        // skip is per group, not per batch.
        let two_groups = |local_id: u32| {
            let root = if local_id == 720021 { 720021 } else { 720011 };
            (local_id == 720011 || local_id == 720021).then(|| ContactPart {
                root_local_id: root,
                ..link_part(local_id)
            })
        };
        let batch = collision_damage(
            &health,
            false,
            &[
                Contact {
                    local_id: 720011,
                    relative_speed: -1.0,
                },
                Contact {
                    local_id: 720021,
                    relative_speed: -1.0,
                },
            ],
            two_groups,
        )
        .expect("the two-group batch");
        assert_eq!(batch.entries.len(), 2);
        assert_eq!(batch.deleted, vec![720011, 720021]);
    }

    #[test]
    fn the_collision_batch_takes_nothing_from_a_god_or_a_detector() {
        let invulnerable = AvatarHealth::default();
        let ground = || {
            vec![Contact {
                local_id: 0,
                relative_speed: -10.0,
            }]
        };
        assert!(
            collision_damage(&invulnerable, false, &ground(), |_| None).is_none(),
            "5748: the invulnerable take nothing"
        );
        let vulnerable = vulnerable();
        // A god takes nothing either, and no prim is deleted for them.
        assert!(
            collision_damage(
                &vulnerable,
                true,
                &[Contact {
                    local_id: 77,
                    relative_speed: -10.0,
                }],
                |_| Some(part(10.0, false)),
            )
            .is_none()
        );
        // A volume-detect prim contributes nothing and is not deleted (5773).
        assert!(
            collision_damage(
                &vulnerable,
                false,
                &[Contact {
                    local_id: 77,
                    relative_speed: -10.0,
                }],
                |_| Some(part(10.0, true)),
            )
            .is_none()
        );
        // A local id the scene does not hold contributes nothing (5773).
        assert!(
            collision_damage(
                &vulnerable,
                false,
                &[Contact {
                    local_id: 77,
                    relative_speed: -10.0,
                }],
                |_| None,
            )
            .is_none()
        );
        // An empty contact set builds nothing (5754).
        assert!(collision_damage(&vulnerable, false, &[], |_| None).is_none());
    }

    #[test]
    fn the_door_clamps_and_reports_the_killer() {
        let mut health = vulnerable();
        let source = Uuid::from_u128(SOURCE);
        let batch = DamageBatch::new(vec![DamageEntry::new(
            source,
            Uuid::nil(),
            77,
            10.0,
            TYPE_GENERIC,
        )]);
        let outcome = apply_damage(&mut health, door(Uuid::nil(), false, None), &batch, true)
            .expect("the door lands");
        assert_eq!(health.health(), 90.0);
        assert_eq!(outcome.send, Some(90.0));
        assert!(!outcome.dead);
        assert_eq!(outcome.kill, None);

        // A negative amount heals and the clamp takes health above 100 to 100
        // (5839–5841). The announce rule still sends, 10.0 past the start of 90.0.
        let batch = DamageBatch::new(vec![DamageEntry::new(
            source,
            Uuid::nil(),
            77,
            -50.0,
            TYPE_GENERIC,
        )]);
        let outcome = apply_damage(&mut health, door(Uuid::nil(), false, None), &batch, false)
            .expect("the heal lands");
        assert_eq!(health.health(), 100.0);
        assert_eq!(outcome.send, Some(100.0));

        // A change of not more than 1.0 with `announce` false stays silent
        // (5853–5854), which is the collision path's rule against per-frame spam.
        let batch = DamageBatch::new(vec![DamageEntry::new(
            source,
            Uuid::nil(),
            77,
            0.5,
            TYPE_IMPACT,
        )]);
        let outcome = apply_damage(&mut health, door(Uuid::nil(), false, None), &batch, false)
            .expect("the small hit lands");
        assert_eq!(health.health(), 99.5);
        assert_eq!(outcome.send, None);
    }

    #[test]
    fn the_door_kills_at_zero_and_the_ground_never_takes_the_killer() {
        // 5833–5834: the last entry whose local id is not the ground's and that
        // left health at or below zero.
        let mut health = vulnerable();
        let source = Uuid::from_u128(SOURCE);
        let batch = DamageBatch::new(vec![
            DamageEntry::ground(60.0),
            DamageEntry::new(source, Uuid::nil(), 77, 60.0, TYPE_IMPACT),
        ]);
        let outcome = apply_damage(&mut health, door(Uuid::nil(), false, None), &batch, false)
            .expect("the batch lands");
        assert_eq!(health.health(), 0.0);
        assert!(outcome.dead);
        assert_eq!(outcome.kill, Some(77));
        assert_eq!(outcome.send, Some(0.0));

        // A ground entry after the killing one does not take the killer away.
        let mut health = vulnerable();
        let batch = DamageBatch::new(vec![
            DamageEntry::new(source, Uuid::nil(), 77, 120.0, TYPE_IMPACT),
            DamageEntry::ground(5.0),
        ]);
        let outcome = apply_damage(&mut health, door(Uuid::nil(), false, None), &batch, true)
            .expect("the batch lands");
        assert_eq!(outcome.kill, Some(77));

        // A batch that only ever reaches the ground has the ground's 0 as its
        // killer, which is what `TriggerAvatarKill` takes (5849).
        let mut health = vulnerable();
        let batch = DamageBatch::new(vec![DamageEntry::ground(200.0)]);
        let outcome = apply_damage(&mut health, door(Uuid::nil(), false, None), &batch, true)
            .expect("the batch lands");
        assert!(outcome.dead);
        assert_eq!(outcome.kill, Some(0));
    }

    #[test]
    fn the_door_takes_nothing_from_a_god_or_an_invulnerable_presence() {
        let batch = DamageBatch::new(vec![DamageEntry::new(
            Uuid::nil(),
            Uuid::nil(),
            77,
            10.0,
            TYPE_GENERIC,
        )]);
        // 5822: the invulnerable take nothing, and their health stays where it is.
        let mut health = AvatarHealth::new(1.0);
        health.set_health(50.0);
        assert!(apply_damage(&mut health, door(Uuid::nil(), false, None), &batch, true).is_none());
        assert_eq!(health.health(), 50.0);

        let mut health = vulnerable();
        health.set_health(50.0);
        let god = Door {
            agent: Uuid::nil(),
            viewer_god: true,
            listener: None,
            may_wait: true,
        };
        assert!(apply_damage(&mut health, god, &batch, true).is_none());
        assert_eq!(health.health(), 50.0, "a god takes nothing either");

        // An empty batch returns as 5819–5820 does.
        let empty = DamageBatch::new(Vec::new());
        assert!(apply_damage(&mut health, door(Uuid::nil(), false, None), &empty, true).is_none());
        assert_eq!(health.health(), 50.0);
    }

    #[test]
    fn the_door_refuses_a_batch_past_its_bound() {
        let mut health = vulnerable();
        let mut entries = vec![DamageEntry::new(
            Uuid::nil(),
            Uuid::nil(),
            1,
            0.0,
            TYPE_GENERIC,
        )];
        entries.resize(DAMAGE_BATCH + 1, entries[0]);
        let batch = DamageBatch::new(entries.clone());
        assert!(apply_damage(&mut health, door(Uuid::nil(), false, None), &batch, true).is_none());
        assert_eq!(health.health(), 100.0);
        // One entry under the bound lands.
        entries.pop();
        let batch = DamageBatch::new(entries);
        assert!(apply_damage(&mut health, door(Uuid::nil(), false, None), &batch, true).is_some());
    }

    #[test]
    fn the_collision_batch_is_refused_before_it_grows_past_the_bound() {
        // `region.damage-batch` charged where the batch is built and not only at
        // the door. A contact set past the cap makes a batch the door would turn
        // away whole, so the walk stops storing at the cap and refuses here: the
        // vector never grows to a length that is thrown away, and the health, the
        // amounts and the deletes are exactly what the door's refusal leaves.
        let health = vulnerable();
        let ground = |count: usize| -> Vec<Contact> {
            (0..count)
                .map(|_| Contact {
                    local_id: 0,
                    relative_speed: -10.0,
                })
                .collect()
        };
        // Exactly at the cap: every contact is an entry, and none is refused.
        let batch = collision_damage(&health, false, &ground(DAMAGE_BATCH), |_| None)
            .expect("a batch at the cap lands");
        assert_eq!(batch.entries.len(), DAMAGE_BATCH);
        assert!(batch.deleted.is_empty());
        // One past: refused whole, as the door would refuse it.
        assert!(
            collision_damage(&health, false, &ground(DAMAGE_BATCH + 1), |_| None).is_none(),
            "the batch past the cap is refused before it is built"
        );
        // A contact set that damages nothing is not refused by the charge: it has
        // no entries to cap, and 5794 hands the door nothing (5754).
        let still = Contact {
            local_id: 0,
            relative_speed: -1.0,
        };
        assert!(collision_damage(&health, false, &[still; DAMAGE_BATCH + 1], |_| None).is_none());
    }

    /// A delivery that posts `count` handlers on threads which sleep `delay` and
    /// then halve entry 0's amount and signal, the shape `PhloxEngine.OnAvatarDamage`
    /// takes (1871–1897): the handler runs on another thread, as the pin's script
    /// thread does, and adjusts the shared batch before it signals.
    struct Tapped {
        count: usize,
        delay: Duration,
        seen: Arc<Mutex<Option<Vec<DamageEntry>>>>,
        applied: Arc<Mutex<Vec<Vec<DamageEntry>>>>,
        kills: Arc<Mutex<Vec<(u32, Uuid)>>>,
    }

    impl Tapped {
        fn new(count: usize, delay: Duration) -> Self {
            Self {
                count,
                delay,
                seen: Arc::new(Mutex::new(None)),
                applied: Arc::new(Mutex::new(Vec::new())),
                kills: Arc::new(Mutex::new(Vec::new())),
            }
        }

        fn seen(&self) -> Option<Vec<DamageEntry>> {
            lock(&self.seen).clone()
        }

        fn applied(&self) -> Vec<Vec<DamageEntry>> {
            lock(&self.applied).clone()
        }

        fn kills(&self) -> Vec<(u32, Uuid)> {
            lock(&self.kills).clone()
        }
    }

    impl DamageListener for Tapped {
        fn avatar_damage(&self, _agent: Uuid, batch: &DamageBatch) -> DamagePosted {
            *lock(&self.seen) = Some(batch.snapshot());
            let done = DamageDone::new();
            for _ in 0..self.count {
                done.add_count();
            }
            for index in 0..self.count {
                let handler_done = done.clone();
                let handler_batch = batch.clone();
                let delay = self.delay;
                let spawned = std::thread::Builder::new()
                    .name(format!("q572-on-damage-{index}"))
                    .spawn(move || {
                        std::thread::sleep(delay);
                        let asked = handler_batch.get(0).map_or(0.0, |entry| entry.amount);
                        handler_batch.adjust(0, asked / 2.0);
                        handler_done.signal();
                    });
                if spawned.is_err() {
                    // A post that could not be made signals at once (1886).
                    done.signal();
                }
            }
            // The door's own count, signalled before the wait as 1887 does.
            done.signal();
            DamagePosted::new(self.count, done)
        }

        fn avatar_damage_applied(&self, _agent: Uuid, batch: &DamageBatch) {
            lock(&self.applied).push(batch.snapshot());
        }

        fn avatar_kill(&self, killer_local_id: u32, agent: Uuid) {
            lock(&self.kills).push((killer_local_id, agent));
        }
    }

    fn batch_of(amount: f32) -> DamageBatch {
        DamageBatch::new(vec![DamageEntry::new(
            Uuid::from_u128(SOURCE),
            Uuid::nil(),
            77,
            amount,
            TYPE_GENERIC,
        )])
    }

    #[test]
    fn the_wait_lets_a_handlers_adjustment_land_before_the_amount() {
        // 1868–1897 and 5826: the handler halves the entry on its own thread and
        // the door waits for it, so what lands is 10.0 and not 20.0, and
        // `final_damage` reports the same 10.0 against the original 20.0.
        let tapped = Tapped::new(1, Duration::from_millis(10));
        let mut health = vulnerable();
        let batch = batch_of(20.0);
        let outcome = apply_damage(
            &mut health,
            door(Uuid::nil(), false, Some(&tapped)),
            &batch,
            true,
        )
        .expect("the batch lands");
        assert_eq!(health.health(), 90.0);
        assert_eq!(outcome.send, Some(90.0));
        let seen = tapped.seen().expect("on_damage ran");
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].original_damage, 20.0);
        assert!(tapped.kills().is_empty(), "no death, so no kill");
        let applied = tapped.applied();
        assert_eq!(applied.len(), 1);
        assert_eq!(applied[0][0].amount, 10.0);
        assert_eq!(applied[0][0].original_damage, 20.0);
    }

    #[test]
    fn the_bound_lands_the_batch_as_adjusted_so_far() {
        // 1888–1890: a handler that has not answered inside 500 ms forfeits its
        // adjustment. Its delay is past the bound, so the amount that lands is the
        // one that was asked for and `final_damage` reports that too.
        let tapped = Tapped::new(1, Duration::from_millis(900));
        let mut health = vulnerable();
        let batch = batch_of(20.0);
        let started = Instant::now();
        let outcome = apply_damage(
            &mut health,
            door(Uuid::nil(), false, Some(&tapped)),
            &batch,
            true,
        )
        .expect("the batch lands");
        let waited = started.elapsed();
        assert!(
            waited >= Duration::from_millis(ON_DAMAGE_WAIT_MS - 60),
            "the door returned after {waited:?}, short of the bound",
            waited = waited,
        );
        assert_eq!(health.health(), 80.0, "the unadjusted 20.0 landed");
        assert_eq!(outcome.send, Some(80.0));
        let applied = tapped.applied();
        assert_eq!(applied.len(), 1);
        assert_eq!(applied[0][0].amount, 20.0);
    }

    #[test]
    fn the_script_thread_skips_the_wait() {
        // 1877 and 1888: `canWait` is false when the caller is the script thread,
        // and the events are merely posted. The handler has not run, so the amount
        // that lands is the one that was asked for, and the door is back at once.
        let tapped = Tapped::new(1, Duration::from_millis(400));
        let mut health = vulnerable();
        let batch = batch_of(20.0);
        let skipped = Door {
            agent: Uuid::nil(),
            viewer_god: false,
            listener: Some(&tapped),
            may_wait: false,
        };
        let started = Instant::now();
        let outcome = apply_damage(&mut health, skipped, &batch, true).expect("the batch lands");
        let waited = started.elapsed();
        assert!(
            waited < Duration::from_millis(200),
            "the skip waited {waited:?} for a handler that takes 400 ms",
            waited = waited,
        );
        assert_eq!(health.health(), 80.0, "the handler had not adjusted yet");
        assert_eq!(outcome.send, Some(80.0));
    }

    #[test]
    fn the_death_fires_the_kill_once_and_a_second_dead_batch_fires_it_again() {
        // 5847–5851: the death sends, fires `TriggerAvatarKill` and returns. The
        // kill fires from the door and not from a one-shot, so one death fires it
        // once — and a second batch that leaves the presence at or below zero
        // fires it again, because health is already 0 and `Health <= 0.0f` holds
        // for any positive amount. The row's "exactly once" is per death.
        struct Counting {
            kills: AtomicUsize,
        }
        impl DamageListener for Counting {
            fn avatar_damage(&self, _agent: Uuid, _batch: &DamageBatch) -> DamagePosted {
                DamagePosted::none()
            }

            fn avatar_damage_applied(&self, _agent: Uuid, _batch: &DamageBatch) {}

            fn avatar_kill(&self, _killer_local_id: u32, _agent: Uuid) {
                self.kills.fetch_add(1, Ordering::Relaxed);
            }
        }

        let counting = Counting {
            kills: AtomicUsize::new(0),
        };
        let mut health = vulnerable();
        let batch = DamageBatch::new(vec![DamageEntry::new(
            Uuid::from_u128(SOURCE),
            Uuid::nil(),
            77,
            100.0,
            TYPE_GENERIC,
        )]);
        let outcome = apply_damage(
            &mut health,
            door(Uuid::nil(), false, Some(&counting)),
            &batch,
            true,
        )
        .expect("the batch lands");
        assert!(outcome.dead);
        assert_eq!(outcome.kill, Some(77));
        assert_eq!(counting.kills.load(Ordering::Relaxed), 1);
        assert_eq!(health.health(), 0.0);

        // The second call the name describes: the same batch on the presence the
        // first one killed. Health is already 0, the amount is positive, so the
        // death test holds again and the kill fires a second time. An
        // implementation that made the kill a one-shot would answer 1 here.
        let second = apply_damage(
            &mut health,
            door(Uuid::nil(), false, Some(&counting)),
            &batch,
            true,
        )
        .expect("the second batch lands");
        assert!(second.dead);
        assert_eq!(second.kill, Some(77));
        assert_eq!(counting.kills.load(Ordering::Relaxed), 2);
        assert_eq!(health.health(), 0.0);
    }
}

// Copyright (c) 2026 Legion Builds
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.PhysicsModules.Jolt.Backend/JoltPhysicsBackend.RayCasts.cs
//     (the budget state 173–220, `RayClock`, `RayTicksToMs`, `RayBudgetTicks`
//      and `RayMaxTested` 189–202, `BeginRayCastBudget` 204–214,
//      `RayCastsRefused` 216–220, the admission and the charge 271–290 and
//      343–361, `FillRayCastStats` and `BudgetStats` 368–385)
//   Source/OpenSim.Region.PhysicsModules.Jolt.Backend/IPhysicsBackend.cs
//     (`RayCastBudget` 588–604, `RayCastBudgetStats` 606–614, `RayCastStatus`
//      616–625, `RayCastBudgetMs` and `RayCastSimulatorBudgetMs`
//      1122–1139, `RayCastMaxTestedHits` 1141–1147, `RayCastClock`
//      1149–1154)
//   Source/OpenSim.Region.PhysicsModules.Jolt/JoltScene.cs
//     (the two budgets drawn separately 2266–2271, `BudgetFor` 2356–2359,
//      `BeginRayCastBudget` on every simulate 2794)
//   Source/OpenSim.Region.PhysicsModules.Jolt/RayCastTimeExceededException.cs
//     (1–29)
// KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4.
// This port remains available under MPL-2.0 and forms part of Ferroan's
// MIT-licensed work.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors.
// SPDX-License-Identifier: MPL-2.0

//! The two per-heartbeat ray-cast budgets (P3.17b).
//!
//! A script's cast and the simulator's own casts are charged to separate
//! allowances, so a script flood that spends one never refuses a cast on the
//! other (`JoltScene.cs` 2266–2271). Every heartbeat starts both again
//! (`BeginRayCastBudget`, at the top of `Simulate`, `JoltScene.cs` 2794). A cast
//! is admitted while the heartbeat has spent less than its allowance, and
//! refused once it has spent all of it; a cast in flight is cut short at the
//! first hit that finds the time left gone.
//!
//! Every reading and every charge is on one [`RayClock`], which a test drives so
//! the arithmetic does not depend on the machine's load
//! (`PhysicsBackendSettings.RayCastClock`, `IPhysicsBackend.cs` 1149–1154). The
//! pin's test clock counts microseconds at one million ticks a second;
//! [`SystemClock`] counts nanoseconds at one thousand million. The allowance is
//! `(long)(ms * frequency / 1000.0)`, and what a cast is charged is its first
//! reading to its last.
//!
//! The counters are cumulative and the capacity report reads them. Pin9 keeps
//! them in `Interlocked` fields because a script thread casts beside the step
//! thread; Ferroan casts only on the physics thread, so this state needs no
//! atomics and every call here runs there.

use std::time::Instant;

/// Which per-heartbeat allowance a cast is charged to (`RayCastBudget`,
/// `IPhysicsBackend.cs` 588–604, its doc comment and the enum).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RayCastBudget {
    /// A cast known to come from a script (`[Jolt] RayCastBudgetMs`).
    Script,
    /// Every other cast: the simulator's own, and a script cast that arrives
    /// with nothing saying it is a script's (`[Jolt]
    /// RayCastSimulatorBudgetMs`).
    #[default]
    Simulator,
    /// Charged to no budget and counted nowhere: the module's warm-up casts.
    /// Never refused; still cut short at the simulator budget's time.
    None,
}

/// How one cast ended (`RayCastStatus`, `IPhysicsBackend.cs` 616–625, its doc
/// comment and the enum).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RayCastStatus {
    /// The cast ran; its hits are returned.
    #[default]
    Ok,
    /// Not cast: the region had spent the cast's budget for this heartbeat.
    Refused,
    /// Stopped part way: it ran past the time left, or past the hits one cast
    /// may test.
    CutShort,
}

/// `RayCastTimeExceededException` (`RayCastTimeExceededException.cs` 18–29).
///
/// The four-argument `RaycastWorld` throws it when the status is not
/// [`RayCastStatus::Ok`], and the script engine reports it as Second Life's
/// `RCERR_CAST_TIME_EXCEEDED`. The five-argument entry has no way to be told, so
/// it answers no hits instead (`JoltScene.cs` 2262–2264).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RayTimeExceeded {
    pub status: RayCastStatus,
}

impl RayTimeExceeded {
    /// The pin's message, chosen by the status (22–27).
    #[must_use]
    pub fn message(&self) -> &'static str {
        match self.status {
            RayCastStatus::Refused => {
                "ray cast refused: the region has spent its ray cast time for this frame"
            }
            _ => {
                "ray cast cut short: it ran past the region's ray cast time or the hits one cast may test"
            }
        }
    }
}

impl core::fmt::Display for RayTimeExceeded {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.message())
    }
}

impl std::error::Error for RayTimeExceeded {}

/// The clock the ray-cast budgets read and charge on
/// (`PhysicsBackendSettings.RayCastClock`).
pub trait RayClock: Send + Sync {
    /// `TimeProvider.GetTimestamp`: the reading, monotonic. Every call moves a
    /// driven clock on, so how often the cast path reads it is part of what a
    /// recording compares.
    fn now(&self) -> i64;
    /// `TimeProvider.TimestampFrequency`.
    fn frequency(&self) -> i64;
}

/// The wall clock: nanoseconds since the worker built it, one nanosecond a tick.
///
/// Pin9 reads `TimeProvider.System`, whose frequency is the platform's: the
/// Windows ticks are 100 ns, and on linux-x64 the frequency measures 1e9 — one
/// nanosecond a tick, as here, with the .NET 10 SDK. The tick count only
/// scales the allowance, so both admit the same milliseconds; what a recording
/// compares exactly is the arithmetic on one clock, and the unit tests drive a
/// step clock that moves on by a fixed number of ticks per reading for that.
pub struct SystemClock {
    epoch: Instant,
}

impl SystemClock {
    #[must_use]
    pub fn new() -> Self {
        Self {
            epoch: Instant::now(),
        }
    }
}

impl Default for SystemClock {
    fn default() -> Self {
        Self::new()
    }
}

impl RayClock for SystemClock {
    fn now(&self) -> i64 {
        i64::try_from(self.epoch.elapsed().as_nanos()).unwrap_or(i64::MAX)
    }

    fn frequency(&self) -> i64 {
        1_000_000_000
    }
}

/// One budget's counters (`RayBudgetState`, `JoltPhysicsBackend.RayCasts.cs`
/// 174–181). `used_ticks` is what this heartbeat has spent; `ticks_total` is
/// what every heartbeat has spent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BudgetCounters {
    pub casts: i64,
    pub refused: i64,
    pub cut_short: i64,
    pub used_ticks: i64,
    pub ticks_total: i64,
}

/// What [`RayBudgets::stats`] reports: the ray fields of
/// `PhysicsCapacityStats` (`IPhysicsBackend.cs` 516–526, the block
/// `FillRayCastStats` (368–377) fills) as that method fills them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RayCapacityStats {
    pub script: BudgetCounters,
    pub simulator: BudgetCounters,
    /// Both budgets' casts together, refused included.
    pub casts: i64,
    pub refused: i64,
    pub cut_short: i64,
    /// Both budgets' time together, in clock ticks.
    pub ticks_total: i64,
    /// The most one heartbeat has spent on both budgets together, in ticks.
    pub ticks_max_heartbeat: i64,
}

impl RayCapacityStats {
    /// One budget's total time in milliseconds (`BudgetStats.MsTotal`).
    #[must_use]
    pub fn ms_total(&self, budget: RayCastBudget, frequency: i64) -> f64 {
        ticks_to_ms(self.counters(budget).ticks_total, frequency)
    }

    /// One budget's counters. [`RayCastBudget::None`] is counted nowhere.
    #[must_use]
    pub fn counters(&self, budget: RayCastBudget) -> BudgetCounters {
        match budget {
            RayCastBudget::Script => self.script,
            RayCastBudget::Simulator => self.simulator,
            RayCastBudget::None => BudgetCounters::default(),
        }
    }

    /// Both budgets' total time in milliseconds (`RayCastMsTotal`): the two
    /// budgets' `MsTotal`s added (`FillRayCastStats`, 375), each converted from
    /// its own ticks (`BudgetStats`, 384, through `RayTicksToMs`, 192). Not the
    /// summed ticks converted once, which can differ in the last bit.
    #[must_use]
    pub fn ms_total_all(&self, frequency: i64) -> f64 {
        ticks_to_ms(self.script.ticks_total, frequency)
            + ticks_to_ms(self.simulator.ticks_total, frequency)
    }

    /// The most one heartbeat spent, in milliseconds (`RayCastMsMaxHeartbeat`).
    #[must_use]
    pub fn ms_max_heartbeat(&self, frequency: i64) -> f64 {
        ticks_to_ms(self.ticks_max_heartbeat, frequency)
    }
}

/// Both budgets' counters with the clock's frequency, so the readout can convert
/// ticks to milliseconds the way `RayTicksToMs` (192) does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RayBudgetReport {
    pub stats: RayCapacityStats,
    pub frequency: i64,
}

impl RayBudgetReport {
    /// One budget's total time in milliseconds (`BudgetStats.MsTotal`).
    #[must_use]
    pub fn ms_total(&self, budget: RayCastBudget) -> f64 {
        self.stats.ms_total(budget, self.frequency)
    }

    /// Both budgets' total time in milliseconds (`RayCastMsTotal`).
    #[must_use]
    pub fn ms_total_all(&self) -> f64 {
        self.stats.ms_total_all(self.frequency)
    }

    /// The most one heartbeat spent, in milliseconds (`RayCastMsMaxHeartbeat`).
    #[must_use]
    pub fn ms_max_heartbeat(&self) -> f64 {
        self.stats.ms_max_heartbeat(self.frequency)
    }
}

/// `ticks * 1000.0 / Frequency` (`RayTicksToMs`, 192).
#[must_use]
pub fn ticks_to_ms(ticks: i64, frequency: i64) -> f64 {
    if frequency <= 0 {
        return 0.0;
    }
    (ticks as f64) * 1000.0 / (frequency as f64)
}

/// The `[Jolt]` milliseconds and the clock a budget reads its allowance from.
#[derive(Clone, Copy, Debug)]
pub struct RayBudgetConfig {
    /// `[Jolt] RayCastBudgetMs`. Zero or negative means the pin's default.
    pub script_ms: f32,
    /// `[Jolt] RayCastSimulatorBudgetMs`. Zero or negative means the pin's
    /// default, and [`RayCastBudget::None`] is cut short at it too.
    pub simulator_ms: f32,
    /// The clock's `TimestampFrequency`.
    pub frequency: i64,
}

/// `PhysicsBackendSettings.DefaultRayCastBudgetMs` (`IPhysicsBackend.cs` 1129).
#[must_use]
pub const fn default_script_budget_ms() -> f32 {
    5.0
}

/// `PhysicsBackendSettings.DefaultRayCastSimulatorBudgetMs` (1139).
#[must_use]
pub const fn default_simulator_budget_ms() -> f32 {
    5.0
}

/// `PhysicsBackendSettings.DefaultRayCastMaxTestedHits` (1147).
#[must_use]
pub const fn default_max_tested_hits() -> i32 {
    1024
}

/// The milliseconds `RayBudgetTicks` (194–200) selects: the cast's own budget's
/// configured value while it is above zero, the pin's default otherwise.
/// [`RayCastBudget::None`] takes the simulator's, as the pin's ternary does.
#[must_use]
pub fn budget_ms(budget: RayCastBudget, config: RayBudgetConfig) -> f32 {
    let configured = match budget {
        RayCastBudget::Script => config.script_ms,
        RayCastBudget::Simulator | RayCastBudget::None => config.simulator_ms,
    };
    if configured > 0.0 {
        configured
    } else if budget == RayCastBudget::Script {
        default_script_budget_ms()
    } else {
        default_simulator_budget_ms()
    }
}

/// `(long)(ms * RayClock.TimestampFrequency / 1000.0)` (`RayBudgetTicks`,
/// 194–200). The C# cast of an out-of-range `double` to `long` is undefined, so a
/// budget past `i64::MAX` ticks saturates there instead; the config parser's
/// ceiling keeps the configured values far below it.
///
/// The multiply is the pin's single-precision one: `ms` is a `float` and
/// `TimestampFrequency` a `long`, so C# rounds the frequency to float and
/// multiplies in float, and only the `/ 1000.0` is double. Widening first
/// rounds the product differently — `RayCastBudgetMs = 1.002`, inside the
/// parser's range (`JoltConfig.cs` 289), has the float
/// 1.00199997425…, whose product with a million ticks a second is 1002000.0
/// (the float spacing there is 0.0625), so the pin allows 1002 ticks where a
/// double product's 1001999.974 truncates to 1001.
#[must_use]
pub fn allowed_ticks(budget: RayCastBudget, config: RayBudgetConfig) -> i64 {
    let ms = budget_ms(budget, config);
    let frequency = config.frequency.max(0) as f32;
    let ticks = f64::from(ms * frequency) / 1000.0;
    // A NaN is not above zero either, and the float-to-int cast below saturates it
    // to zero; saying so here keeps the conversion out of the question.
    if ticks.is_nan() || ticks <= 0.0 {
        return 0;
    }
    if ticks >= i64::MAX as f64 {
        return i64::MAX;
    }
    ticks as i64
}

/// What an admitted cast may spend: the heartbeat's allowance and what it has
/// already spent on this budget (`RayCastBounded` 273–290).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Admission {
    pub allowed: i64,
    pub used: i64,
}

impl Admission {
    /// `start + (allowed - used)`, the deadline the collector compares every
    /// reading against (290). Saturating: an allowance past `i64::MAX` is the
    /// warm-up's and the test clocks' never-reached limit.
    #[must_use]
    pub fn deadline_after(&self, start: i64) -> i64 {
        start.saturating_add(self.allowed.saturating_sub(self.used))
    }
}

/// Both budgets and the two whole-heartbeat totals
/// (`JoltPhysicsBackend.RayCasts.cs` 183–187).
#[derive(Clone, Copy, Debug, Default)]
pub struct RayBudgets {
    script: BudgetCounters,
    simulator: BudgetCounters,
    used_all: i64,
    ticks_max_heartbeat: i64,
}

impl RayBudgets {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// `BeginRayCastBudget` (204–214): both budgets' spent time and the
    /// combined total start again. The pin does this under the lock every cast
    /// holds, so no cast is in flight across the new heartbeat's start; on the
    /// physics thread nothing else reads this state.
    pub fn begin_heartbeat(&mut self) {
        self.script.used_ticks = 0;
        self.simulator.used_ticks = 0;
        self.used_all = 0;
    }

    fn state(&mut self, budget: RayCastBudget) -> Option<&mut BudgetCounters> {
        match budget {
            RayCastBudget::Script => Some(&mut self.script),
            RayCastBudget::Simulator => Some(&mut self.simulator),
            // `RayCastBudget.None` is charged and counted nowhere (271–272).
            RayCastBudget::None => None,
        }
    }

    fn state_read(&self, budget: RayCastBudget) -> Option<&BudgetCounters> {
        match budget {
            RayCastBudget::Script => Some(&self.script),
            RayCastBudget::Simulator => Some(&self.simulator),
            RayCastBudget::None => None,
        }
    }

    /// `Casts` and then the admission test (277–284). A returned `None` is
    /// [`RayCastStatus::Refused`]: the counter moved, the cast did not run, and
    /// the clock was not read. That is not the budget variant
    /// [`RayCastBudget::None`], which is always admitted and counted nowhere.
    pub fn begin_cast(
        &mut self,
        budget: RayCastBudget,
        config: RayBudgetConfig,
    ) -> Option<Admission> {
        let allowed = allowed_ticks(budget, config);
        let Some(counters) = self.state(budget) else {
            return Some(Admission { allowed, used: 0 });
        };
        counters.casts = counters.casts.saturating_add(1);
        let used = counters.used_ticks;
        if used >= allowed {
            counters.refused = counters.refused.saturating_add(1);
            return None;
        }
        Some(Admission { allowed, used })
    }

    /// `UsedTicks += spent` and the two totals (354–360).
    pub fn charge(&mut self, budget: RayCastBudget, spent: i64) {
        let Some(counters) = self.state(budget) else {
            return;
        };
        counters.used_ticks = counters.used_ticks.saturating_add(spent);
        counters.ticks_total = counters.ticks_total.saturating_add(spent);
        self.used_all = self.used_all.saturating_add(spent);
        if self.used_all > self.ticks_max_heartbeat {
            self.ticks_max_heartbeat = self.used_all;
        }
    }

    /// `CutShort` (317–318).
    pub fn note_cut_short(&mut self, budget: RayCastBudget) {
        if let Some(counters) = self.state(budget) {
            counters.cut_short = counters.cut_short.saturating_add(1);
        }
    }

    /// `RayCastsRefused` (216–217): none for the warm-up's budget.
    #[must_use]
    pub fn refused(&self, budget: RayCastBudget) -> i64 {
        match budget {
            RayCastBudget::None => 0,
            RayCastBudget::Script => self.script.refused,
            RayCastBudget::Simulator => self.simulator.refused,
        }
    }

    /// One budget's counters, for the readout.
    #[must_use]
    pub fn counters(&self, budget: RayCastBudget) -> BudgetCounters {
        match budget {
            RayCastBudget::Script => self.script,
            RayCastBudget::Simulator => self.simulator,
            RayCastBudget::None => BudgetCounters::default(),
        }
    }

    /// The spent time this heartbeat has charged to `budget`, before the cast
    /// now arriving (`used` at 274).
    #[must_use]
    pub fn used(&self, budget: RayCastBudget) -> i64 {
        self.state_read(budget)
            .map_or(0, |counters| counters.used_ticks)
    }

    /// The most one heartbeat has spent on both budgets together.
    #[must_use]
    pub fn ticks_max_heartbeat(&self) -> i64 {
        self.ticks_max_heartbeat
    }

    /// What the capacity report reads (`FillRayCastStats` 368–377).
    #[must_use]
    pub fn stats(&self) -> RayCapacityStats {
        RayCapacityStats {
            script: self.script,
            simulator: self.simulator,
            casts: self.script.casts.saturating_add(self.simulator.casts),
            refused: self.script.refused.saturating_add(self.simulator.refused),
            cut_short: self
                .script
                .cut_short
                .saturating_add(self.simulator.cut_short),
            ticks_total: self
                .script
                .ticks_total
                .saturating_add(self.simulator.ticks_total),
            ticks_max_heartbeat: self.ticks_max_heartbeat,
        }
    }
}

/// A clock a test drives, shared by the tests in this module and by the replay
/// of the P3.17b recording, which names its step and its frequency in the
/// fixture.
#[cfg(test)]
pub(crate) mod test_clock {
    use super::RayClock;

    /// `StepClock.TimestampFrequency` (`RayCastAndPushLimitTests.cs` 466): the
    /// clock counts microseconds, so a tick is one millionth of a second.
    pub(crate) const FREQUENCY: i64 = 1_000_000;

    /// The pin's own test clock (`RayCastAndPushLimitTests.cs` 462–469): it
    /// counts microseconds and moves on by `step` every time it is read, so what
    /// a cast costs is how often the cast path reads it.
    pub(crate) struct StepClock {
        now: std::sync::atomic::AtomicI64,
        step: std::sync::atomic::AtomicI64,
    }

    impl StepClock {
        pub(crate) fn new(step: i64) -> Self {
            Self {
                now: std::sync::atomic::AtomicI64::new(0),
                step: std::sync::atomic::AtomicI64::new(step),
            }
        }

        /// `StepClock.Now`: the readings taken so far, without moving on.
        pub(crate) fn readings(&self) -> i64 {
            self.now.load(std::sync::atomic::Ordering::SeqCst)
        }
    }

    impl RayClock for StepClock {
        fn now(&self) -> i64 {
            // `Interlocked.Add(ref _now, Step) - Step`: the reading, then the
            // step.
            self.now.fetch_add(
                self.step.load(std::sync::atomic::Ordering::SeqCst),
                std::sync::atomic::Ordering::SeqCst,
            )
        }

        fn frequency(&self) -> i64 {
            FREQUENCY
        }
    }
}

#[cfg(test)]
mod tests {
    use super::test_clock::StepClock;
    use super::*;

    fn config(script_ms: f32, simulator_ms: f32) -> RayBudgetConfig {
        RayBudgetConfig {
            script_ms,
            simulator_ms,
            frequency: 1_000_000,
        }
    }

    /// `RayBudgetTicks`: 5 ms at one million ticks a second is 5000, the pin's
    /// own `BudgetTicks` (`RayCastAndPushLimitTests.cs` 471–474).
    #[test]
    fn the_allowance_is_the_configured_milliseconds_in_ticks() {
        assert_eq!(5000, allowed_ticks(RayCastBudget::Script, config(5.0, 5.0)));
        assert_eq!(
            5000,
            allowed_ticks(RayCastBudget::Simulator, config(5.0, 5.0))
        );
        assert_eq!(1000, allowed_ticks(RayCastBudget::Script, config(1.0, 5.0)));
        assert_eq!(
            100,
            allowed_ticks(RayCastBudget::Simulator, config(5.0, 0.1))
        );
        // Zero and a negative value take the pin's default, and `None` takes the
        // simulator's (`RayBudgetTicks` 196–199).
        assert_eq!(5000, allowed_ticks(RayCastBudget::Script, config(0.0, 5.0)));
        assert_eq!(
            5000,
            allowed_ticks(RayCastBudget::Script, config(-1.0, 5.0))
        );
        assert_eq!(5000, allowed_ticks(RayCastBudget::None, config(1.0, 5.0)));
        assert_eq!(7500, allowed_ticks(RayCastBudget::None, config(1.0, 7.5)));
        // A configured value that is not above zero takes the default, and a NaN
        // is not above zero either (`_settings.RayCastBudgetMs > 0f`, 196-197).
        assert_eq!(
            5000,
            allowed_ticks(RayCastBudget::Script, config(f32::NAN, 5.0))
        );
        // A zero frequency admits nothing: five milliseconds of no ticks.
        assert_eq!(
            0,
            allowed_ticks(
                RayCastBudget::Script,
                RayBudgetConfig {
                    script_ms: 5.0,
                    simulator_ms: 5.0,
                    frequency: 0,
                }
            )
        );
    }

    /// The pin multiplies in float (`RayBudgetTicks`, 194–200: `float ms`,
    /// `ms * RayClock.TimestampFrequency` with the long rounded to float, then
    /// the `/ 1000.0` in double). `RayCastBudgetMs = 1.002` is inside the
    /// parser's range (`JoltConfig.cs` 289, 0.1 to 1000) and its float is
    /// 1.00199997425…: at a million ticks a second the float product rounds to
    /// 1002000.0 — the spacing there is 0.0625 — so the pin allows 1002 ticks,
    /// where a double product's 1001999.974 truncates to 1001. At the wall
    /// clock's billion the pin gives 1002000 and the double 1001999. The
    /// parser's ceiling at that billion is the review's worked case: 1000 ms
    /// times 1e9 is 1e12, past the 24-bit mantissa — the spacing over
    /// [2^39, 2^40) is 65536 — so the product rounds to 999,999,995,904 and
    /// the pin allows 999,999,995 ticks, where a double product's exact 1e12
    /// allows 1,000,000,000. A double multiply anywhere in the allowance turns
    /// this test red.
    #[test]
    fn the_allowance_multiplies_in_float_as_the_pin_does() {
        let million = RayBudgetConfig {
            script_ms: 1.002,
            simulator_ms: 1.002,
            frequency: 1_000_000,
        };
        assert_eq!(1002, allowed_ticks(RayCastBudget::Script, million));
        assert_eq!(1002, allowed_ticks(RayCastBudget::Simulator, million));
        let billion = RayBudgetConfig {
            frequency: 1_000_000_000,
            ..million
        };
        assert_eq!(1002000, allowed_ticks(RayCastBudget::Script, billion));
        // The parser's ceiling (`JoltConfig.cs` 289–290) at the wall clock's
        // billion: the float product 1000 times 1e9 rounds down to
        // 999,999,995,904, and the pin truncates 999999995.904 to 999,999,995.
        let ceiling = RayBudgetConfig {
            script_ms: 1000.0,
            simulator_ms: 1000.0,
            frequency: 1_000_000_000,
        };
        assert_eq!(999_999_995, allowed_ticks(RayCastBudget::Script, ceiling));
        assert_eq!(
            999_999_995,
            allowed_ticks(RayCastBudget::Simulator, ceiling)
        );
    }

    /// A cast is admitted while the heartbeat has spent less than the allowance
    /// and refused once it has spent all of it, and a refused cast still counts
    /// as made (`RayCastBounded` 277–284).
    #[test]
    fn casts_are_admitted_until_the_budget_is_spent() {
        let mut budgets = RayBudgets::new();
        let cfg = config(5.0, 5.0);
        let first = budgets.begin_cast(RayCastBudget::Script, cfg);
        assert_eq!(Some(5000), first.map(|a| a.allowed));
        assert_eq!(Some(0), first.map(|a| a.used));
        budgets.charge(RayCastBudget::Script, 4000);
        let second = budgets.begin_cast(RayCastBudget::Script, cfg);
        assert_eq!(
            Some(Admission {
                allowed: 5000,
                used: 4000,
            }),
            second
        );
        // Exactly at the allowance is refused: the test is `used >= allowed`.
        budgets.charge(RayCastBudget::Script, 1000);
        assert_eq!(None, budgets.begin_cast(RayCastBudget::Script, cfg));
        assert_eq!(None, budgets.begin_cast(RayCastBudget::Script, cfg));
        let stats = budgets.stats();
        // Four casts were begun, two of them refused, and a refused cast still
        // counts as made (`Interlocked.Increment(ref b.Casts)` comes first).
        assert_eq!(4, stats.script.casts);
        assert_eq!(2, stats.script.refused);
        assert_eq!(5000, stats.script.used_ticks);
        assert_eq!(5000, stats.script.ticks_total);
        // The other budget is untouched: running one out never refuses the other.
        assert_eq!(0, stats.simulator.casts);
        assert_eq!(
            Some(Admission {
                allowed: 5000,
                used: 0
            }),
            budgets.begin_cast(RayCastBudget::Simulator, cfg)
        );
    }

    /// `BeginRayCastBudget` starts both budgets' spent time and the combined
    /// total again, and leaves the cumulative counters (`JoltScene.cs` 2794).
    #[test]
    fn a_new_heartbeat_puts_the_time_back() {
        let mut budgets = RayBudgets::new();
        let cfg = config(1.0, 1.0);
        for _ in 0..3 {
            budgets.begin_cast(RayCastBudget::Script, cfg);
            budgets.charge(RayCastBudget::Script, 1000);
        }
        budgets.begin_cast(RayCastBudget::Simulator, cfg);
        budgets.charge(RayCastBudget::Simulator, 1000);
        budgets.begin_heartbeat();
        assert_eq!(0, budgets.used(RayCastBudget::Script));
        assert_eq!(0, budgets.used(RayCastBudget::Simulator));
        // The maximum is cumulative: `BeginRayCastBudget` (204-214) exchanges the
        // two budgets' spent time and the combined total, and leaves
        // `_rayTicksMaxHeartbeat` alone (376).
        assert_eq!(4000, budgets.ticks_max_heartbeat());
        let stats = budgets.stats();
        assert_eq!(3, stats.script.casts);
        assert_eq!(3000, stats.script.ticks_total);
        assert_eq!(1, stats.simulator.casts);
        // The spent time is there again in the next heartbeat.
        assert!(budgets.begin_cast(RayCastBudget::Script, cfg).is_some());
    }

    /// The whole-heartbeat maximum is the most either budget spent in one
    /// heartbeat together (`_rayTicksMaxHeartbeat`, 357–360 and 376).
    #[test]
    fn the_heartbeat_maximum_counts_both_budgets_together() {
        let mut budgets = RayBudgets::new();
        let cfg = config(10.0, 10.0);
        budgets.begin_cast(RayCastBudget::Script, cfg);
        budgets.charge(RayCastBudget::Script, 3000);
        budgets.begin_cast(RayCastBudget::Simulator, cfg);
        budgets.charge(RayCastBudget::Simulator, 2000);
        assert_eq!(5000, budgets.ticks_max_heartbeat());
        budgets.begin_heartbeat();
        budgets.begin_cast(RayCastBudget::Script, cfg);
        budgets.charge(RayCastBudget::Script, 1000);
        assert_eq!(5000, budgets.ticks_max_heartbeat());
        let stats = budgets.stats();
        assert_eq!(5000, stats.ticks_max_heartbeat);
        // `RayCastMsTotal` is the two budgets' cumulative totals added (375), so
        // the second heartbeat's thousand adds to the first's four thousand.
        assert_eq!(6000, stats.ticks_total);
    }

    /// `RayCastMsTotal` is the two budgets' converted totals added
    /// (`FillRayCastStats`, 375): each budget's ticks convert to milliseconds
    /// on their own (`BudgetStats`, 384, `RayTicksToMs`, 192) and the two
    /// doubles are added. Converting the summed ticks once can differ in the
    /// last bit: at a billion ticks a second, one tick and four convert to
    /// 1e-06 and 4e-06, whose sum is 4.9999999999999996e-06, where five ticks
    /// convert to 5e-06. Converting the sum instead turns this test red.
    #[test]
    fn the_total_milliseconds_adds_the_two_converted_budgets() {
        let stats = RayCapacityStats {
            script: BudgetCounters {
                ticks_total: 1,
                ..BudgetCounters::default()
            },
            simulator: BudgetCounters {
                ticks_total: 4,
                ..BudgetCounters::default()
            },
            // What `RayBudgets::stats` computes for the summed field, so a
            // mutation that converts it once reads five ticks, not a stale zero.
            ticks_total: 5,
            ..RayCapacityStats::default()
        };
        let total = stats.ms_total_all(1_000_000_000);
        assert_eq!(1e-06 + 4e-06, total);
        assert_ne!(5e-06, total);
    }

    /// `RayCastsRefused` answers none for the warm-up's budget (216–217), and
    /// `RayCastBudget.None` is admitted and charged nowhere (271–272, 343–352).
    #[test]
    fn the_warm_up_budget_is_never_refused_and_counted() {
        let mut budgets = RayBudgets::new();
        let cfg = config(0.0, 0.0);
        for _ in 0..50 {
            assert!(budgets.begin_cast(RayCastBudget::None, cfg).is_some());
            budgets.charge(RayCastBudget::None, 1000);
            budgets.note_cut_short(RayCastBudget::None);
        }
        assert_eq!(0, budgets.refused(RayCastBudget::None));
        let stats = budgets.stats();
        assert_eq!(0, stats.casts);
        assert_eq!(0, stats.cut_short);
        assert_eq!(0, stats.ticks_total);
        assert_eq!(0, budgets.ticks_max_heartbeat());
        // A counted budget is.
        budgets.begin_cast(RayCastBudget::Script, cfg);
        budgets.charge(RayCastBudget::Script, 1000);
        budgets.note_cut_short(RayCastBudget::Script);
        let stats = budgets.stats();
        assert_eq!(1, stats.script.cut_short);
        assert_eq!(1000, stats.ticks_total);
    }

    /// `ticks_to_ms` is `ticks * 1000.0 / Frequency` (192), and the pin's test
    /// clock at one million ticks a second charges a cast `(reads + 1) * step`.
    #[test]
    fn the_step_clock_charges_the_readings_it_takes() {
        let clock = StepClock::new(250);
        assert_eq!(1_000_000, clock.frequency());
        let start = clock.now();
        assert_eq!(0, start);
        // Three hits: one reading each, then the charge's own reading.
        for _ in 0..3 {
            assert!(clock.now() > start - 1);
        }
        let spent = clock.now() - start;
        assert_eq!(1000, spent);
        assert_eq!(1.0, ticks_to_ms(spent, clock.frequency()));
        assert_eq!(0.0, ticks_to_ms(1, 0));
        // The reading, then the step: `Now` is every reading's sum.
        let before = clock.readings();
        let read = clock.now();
        assert_eq!(before, read);
        assert_eq!(before + 250, clock.readings());
    }

    /// The four-argument entry's exception carries the status and the pin's
    /// message for it (`RayCastTimeExceededException.cs` 22–27).
    #[test]
    fn the_exception_carries_the_status_and_its_message() {
        let refused = RayTimeExceeded {
            status: RayCastStatus::Refused,
        };
        assert_eq!(
            "ray cast refused: the region has spent its ray cast time for this frame",
            refused.message()
        );
        let cut = RayTimeExceeded {
            status: RayCastStatus::CutShort,
        };
        assert_eq!(
            "ray cast cut short: it ran past the region's ray cast time or the hits one cast may test",
            cut.message()
        );
        assert_eq!(
            "ray cast refused: the region has spent its ray cast time for this frame",
            refused.to_string()
        );
    }

    /// `Admission::deadline_after` is `start + (allowed - used)` (290), and an
    /// allowance past what fits saturates instead of wrapping.
    #[test]
    fn the_deadline_is_the_start_plus_what_is_left() {
        let admission = Admission {
            allowed: 5000,
            used: 1500,
        };
        assert_eq!(7000, admission.deadline_after(3500));
        let whole = Admission {
            allowed: i64::MAX,
            used: 0,
        };
        assert_eq!(i64::MAX, whole.deadline_after(10));
    }
}

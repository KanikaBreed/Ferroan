// Copyright (c) 2026 Legion Builds
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.PhysicsModules.Jolt/JoltScene.cs
//   Source/OpenSim.Region.PhysicsModules.Jolt/CapacityReport.cs
//   Source/OpenSim.Region.PhysicsModules.Jolt/JoltMetrics.cs
//   Source/OpenSim.Region.PhysicsModules.Jolt/SubstepAccumulator.cs
//   Source/OpenSim.Region.PhysicsModules.Jolt.Backend/IPhysicsBackend.cs
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4.
// This port remains available under MPL-2.0 and forms part of Ferroan's
// GPL-3.0-or-later work.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors.
// SPDX-License-Identifier: MPL-2.0

//! `jolt` console text from fixed counts.
//!
//! One command is registered, `jolt`, with twelve read-only names
//! (`JoltScene.cs` 626–647). Capacity lines are `CapacityReport`. Metrics
//! lines are `JoltMetrics.RecordRegionInit` and `Report`. Process RSS and the
//! process thread count are masked. `charframe` stores the step window and
//! the jump-trace flag (`JoltScene.cs` 751–759 and 2836–2874). Terrain, probe,
//! height, avatar, sit, sensor, ray, reload and vehicle queries are later rows.
//! No command is added to the Ferroan console.

use crate::substep::{MAX_STEPS_PER_FRAME, SubstepAccumulator};

const SCENE: &str = "[JOLT SCENE]";
const METRICS: &str = "[JOLT METRICS]";
const REGION: &str = "North";
const INTERVAL_SECONDS: i64 = 30;
const AUTO_MAX_THREADS: i32 = 4;
const MAX_JOB_POOLS: i32 = 64;
const FRAME_STEP: f64 = 0.0908;
const GATE_FRACTION: f64 = 0.20;

/// The twelve names `RegisterConsoleCommands` always registers, in source order.
pub const READ_ONLY_COMMANDS: [&str; 12] = [
    "capacity",
    "metrics",
    "terraintest",
    "probe",
    "heights",
    "avatarstatus",
    "charframe",
    "sitstatus",
    "sensortest",
    "raytest",
    "reloadcheck",
    "vehiclestatus",
];

const USAGE: &str = "jolt capacity | metrics | terraintest | probe <x> <y> | heights <x> <y> | avatarstatus | charframe [secs] | sitstatus | sensortest | raytest | reloadcheck | vehiclestatus";

const DESCRIPTION: &str = "Jolt physics diagnostics for the current region: capacity and step metrics, terrain and ray probes, avatar, sit, vehicle and reload status. None of them changes the region.";

/// How `[Jolt] ThreadCount` was chosen.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ThreadSource {
    Automatic,
    Set,
    Deterministic,
}

struct RayBudget {
    casts: i64,
    refused: i64,
    cut_short: i64,
    ms_total: f64,
}

struct Counts {
    rejected_non_finite: i64,
    ray_casts: i64,
    ray_refused: i64,
    ray_cut: i64,
    ray_ms: f64,
    ray_ms_max: f64,
    script: RayBudget,
    simulator: RayBudget,
    manifold_steps: i64,
    body_pair_steps: i64,
    contact_steps: i64,
    manifold: bool,
    body_pair: bool,
    contact: bool,
    refused: i64,
    live: i32,
    active: i32,
    max_bodies: i32,
    max_pairs: i32,
    max_contacts: i32,
    characters: i32,
    ring: i32,
    dropped: i64,
    job_threads: i32,
    job_pools: i32,
    threads_per_pool: i32,
    source: ThreadSource,
    pool_index: i32,
    gate_waits: i64,
    gate_ms: f64,
    gate_ms_max: f64,
    peak_inside: i32,
    fair: bool,
    pools_requested: i32,
    limited_by: Option<&'static str>,
    lock_waits: i64,
    lock_ms: f64,
    lock_ms_max: f64,
}

struct SceneBuffers {
    body: i32,
    body_overflow: i64,
    character: i32,
    character_full: i64,
    contact: i32,
    contact_overflow: i64,
}

enum Steps {
    Heartbeat,
    Fixed {
        rate_hz: f32,
        taken: i64,
        capped: i64,
    },
}

/// The fixture body the pinned formatters produce, with process RSS and the
/// process thread count already masked.
pub fn jolt_console_text() -> String {
    let mut cases = Vec::new();
    cases.push(("register", register_text()));
    cases.push((
        "capacity-quiet",
        render(&quiet(), SceneBuffers::new(0, 0), Steps::Heartbeat, None),
    ));
    let limited = pool_limit_reason(4);
    cases.push((
        "capacity-busy",
        render(
            &busy(limited),
            SceneBuffers::new(8, 2),
            fixed_steps(45.0, Some(100.0)),
            Some("fixed-interval"),
        ),
    ));
    cases.push((
        "capacity-deterministic",
        render(
            &deterministic(),
            SceneBuffers::new(1, 0),
            fixed_steps(11.5, None),
            None,
        ),
    ));
    let base = quiet();
    cases.push(("warning-none", text_or_null(warning(&base, &base, 10.0))));
    cases.push((
        "warning-contact",
        text_or_null(warning(&base, &contact_full(), 10.0)),
    ));
    cases.push((
        "warning-manifold-refused",
        text_or_null(warning(&base, &manifold_refused(), 10.0)),
    ));
    cases.push((
        "warning-refused",
        text_or_null(warning(&base, &refused_only(), 10.0)),
    ));
    cases.push((
        "warning-all-flags",
        text_or_null(warning(&base, &all_flags(), 10.0)),
    ));
    cases.push(("gate-under", text_or_null(gate(39.0, 200.0, 0, 1))));
    cases.push(("gate-edge", text_or_null(gate(40.0, 200.0, 0, 1))));
    cases.push(("gate-over", text_or_null(gate(50.0, 200.0, 1, 2))));
    cases.push(("gate-no-frame", text_or_null(gate(50.0, 0.0, 0, 1))));
    cases.push(("threads-automatic", threads_how(&base)));
    cases.push(("threads-set", threads_how(&busy(limited))));
    cases.push(("threads-deterministic", threads_how(&deterministic())));
    cases.push(("pools-startup-one", pools_startup(&base)));
    let mut many = quiet();
    many.job_pools = 3;
    many.threads_per_pool = 1;
    cases.push(("pools-startup-many", pools_startup(&many)));
    cases.push(("pools-in-use", pools_in_use(&base)));
    cases.push(("pools-limited", pools_in_use(&busy(limited))));
    cases.push(("pool-limit-one", text_or_null(pool_limit_warning(1))));
    cases.push(("pool-limit-four", text_or_null(pool_limit_warning(4))));
    cases.push(("pool-limit-clamp", text_or_null(pool_limit_warning(100))));
    cases.push(("pool-limit-unset", text_or_null(pool_limit_warning(0))));
    cases.push(("metrics-before", metrics_command(false)));
    cases.push(("metrics-init", metrics_init()));
    cases.push(("metrics-after", metrics_command(true)));
    cases.push(("charframe-default", charframe(10, None)));
    cases.push(("charframe-one", charframe(0, Some(1))));
    cases.push(("charframe-bad", charframe(4, None)));
    cases.push(("charframe-zero", charframe(7, Some(0))));
    cases.push(("charframe-negative", charframe(100, Some(-5))));
    cases.push(("usage-unknown", usage_unknown()));
    cases.push(("no-backend", format!("{SCENE} no backend.")));
    cases.push(("wrong-scene", String::new()));
    format_cases(&cases)
}

fn format_cases(cases: &[(&str, String)]) -> String {
    let mut body = String::from(
        "format 1\nsimulated false\nnative unloaded\nclock injected\nmasked rss process-threads\nbody_queries not_called\n",
    );
    for (name, text) in cases {
        let len = text.len();
        body.push_str("case ");
        body.push_str(name);
        body.push(' ');
        body.push_str(&len.to_string());
        body.push('\n');
        body.push_str(text);
        body.push('\n');
    }
    body
}

fn register_text() -> String {
    let mut text = String::new();
    text.push_str("module Physics\nshared false\ncommand jolt\nadds 1\nusage ");
    text.push_str(USAGE);
    text.push_str("\ndescription ");
    text.push_str(DESCRIPTION);
    text.push('\n');
    for name in READ_ONLY_COMMANDS {
        text.push_str("name ");
        text.push_str(name);
        text.push('\n');
    }
    text.pop();
    text
}

fn render(stats: &Counts, buffers: SceneBuffers, steps: Steps, interval: Option<&str>) -> String {
    let mut text = String::new();
    let line = |text: &mut String, row: String| {
        text.push_str(&row);
        text.push('\n');
    };
    line(&mut text, format!("{SCENE} capacity for '{REGION}':"));
    line(
        &mut text,
        format!(
            "  bodies            live={} active={} MaxBodies={} refused={}",
            stats.live, stats.active, stats.max_bodies, stats.refused
        ),
    );
    line(
        &mut text,
        format!(
            "  caps              MaxBodyPairs={} MaxContactConstraints={}",
            stats.max_pairs, stats.max_contacts
        ),
    );
    line(
        &mut text,
        format!(
            "  update errors     last={} steps: BodyPairCacheFull={} ManifoldCacheFull={} ContactConstraintsFull={}",
            error_name(stats),
            stats.body_pair_steps,
            stats.manifold_steps,
            stats.contact_steps
        ),
    );
    line(
        &mut text,
        format!("  characters        {}", stats.characters),
    );
    line(
        &mut text,
        format!(
            "  contact ring      capacity={} dropped={} (cumulative)",
            stats.ring, stats.dropped
        ),
    );
    line(
        &mut text,
        format!(
            "  job pools         JobPools={} threadsPerPool={} (ThreadCount {}; process-wide); {}",
            stats.job_pools,
            stats.threads_per_pool,
            stats.job_threads,
            threads_how(stats)
        ),
    );
    line(
        &mut text,
        format!("  pools in use      {}", pools_in_use(stats)),
    );
    line(
        &mut text,
        format!(
            "  this region       pool={} waits={} waitMs total={} max={}; pool peakInside={}",
            stats.pool_index,
            stats.gate_waits,
            fmt_1(stats.gate_ms),
            fmt_1(stats.gate_ms_max),
            stats.peak_inside
        ),
    );
    let handoff = if stats.fair {
        "first come, first served ([Jolt] JobPoolFairHandoff = true)"
    } else {
        "default lock ([Jolt] JobPoolFairHandoff = false)"
    };
    line(&mut text, format!("  pool handoff      {handoff}"));
    line(
        &mut text,
        format!(
            "  region lock       waits={} waitMs total={} max={} (steps that waited for this region's own lock, cumulative)",
            stats.lock_waits,
            fmt_1(stats.lock_ms),
            fmt_1(stats.lock_ms_max)
        ),
    );
    let last = interval.map(str::to_string).unwrap_or_else(|| {
        format!("none finished yet (one closes about every {INTERVAL_SECONDS} s)")
    });
    line(&mut text, format!("  last interval     {last}"));
    line(
        &mut text,
        format!("  rejected non-finite  {}", stats.rejected_non_finite),
    );
    line(
        &mut text,
        format!(
            "  script ray casts  {} ([Jolt] RayCastBudgetMs)",
            ray_budget(&stats.script)
        ),
    );
    line(
        &mut text,
        format!(
            "  other ray casts   {} ([Jolt] RayCastSimulatorBudgetMs: rez placement, landing, YEngine llCastRay)",
            ray_budget(&stats.simulator)
        ),
    );
    line(
        &mut text,
        format!(
            "  ray casts, both   made={} refused={} cutShort={} ms total={} most in one heartbeat={}",
            stats.ray_casts,
            stats.ray_refused,
            stats.ray_cut,
            fmt_1(stats.ray_ms),
            fmt_2(stats.ray_ms_max)
        ),
    );
    text.push_str(&format!(
        "  scene buffers     bodies={} (overflowed {} steps) characters={} (full {} steps) contacts={} (overflowed {} steps)",
        buffers.body,
        buffers.body_overflow,
        buffers.character,
        buffers.character_full,
        buffers.contact,
        buffers.contact_overflow
    ));
    text.push('\n');
    match steps {
        Steps::Heartbeat => text.push_str(
            "  physics steps     one per heartbeat ([Jolt] PhysicsStepRate = 0)",
        ),
        Steps::Fixed {
            rate_hz,
            taken,
            capped,
        } => text.push_str(&format!(
            "  physics steps     {} Hz, {taken} taken; heartbeats capped at {MAX_STEPS_PER_FRAME} steps: {capped}",
            fmt_hash(rate_hz)
        )),
    }
    text
}

fn warning(prev: &Counts, cur: &Counts, seconds: f64) -> Option<String> {
    let mut dropped = Vec::new();
    let mut keys = Vec::new();
    let mut flag = |name: &str, delta: i64, key: &str| {
        if delta <= 0 {
            return;
        }
        dropped.push(format!("{name} x{delta}"));
        if !keys.iter().any(|have| have == key) {
            keys.push(key.to_string());
        }
    };
    flag(
        "ContactConstraintsFull",
        cur.contact_steps - prev.contact_steps,
        "MaxContactConstraints",
    );
    flag(
        "BodyPairCacheFull",
        cur.body_pair_steps - prev.body_pair_steps,
        "MaxBodyPairs",
    );
    flag(
        "ManifoldCacheFull",
        cur.manifold_steps - prev.manifold_steps,
        "MaxBodyPairs",
    );
    if cur.manifold_steps > prev.manifold_steps
        && !keys.iter().any(|key| key == "MaxContactConstraints")
    {
        keys.push("MaxContactConstraints".to_string());
    }
    let refused = cur.refused - prev.refused;
    if dropped.is_empty() && refused <= 0 {
        return None;
    }
    let span = format!("{}s", fmt_0(seconds));
    let mut text = format!("{SCENE} {REGION}:");
    if !dropped.is_empty() {
        text.push_str(" collisions dropped (");
        text.push_str(&dropped.join(", "));
        text.push_str(" in ");
        text.push_str(&span);
        text.push_str(") - raise [Jolt] ");
        text.push_str(&keys.join(", "));
    }
    if refused > 0 {
        if !dropped.is_empty() {
            text.push(';');
        }
        text.push_str(&format!(
            " bodies refused (MaxBodies {} reached x{refused} in {span}; those prims have no physics) - raise [Jolt] MaxBodies",
            cur.max_bodies
        ));
    }
    Some(text)
}

fn gate(wait_ms: f64, frame_ms: f64, pool_index: i32, job_pools: i32) -> Option<String> {
    if frame_ms <= 0.0 || wait_ms <= GATE_FRACTION * frame_ms {
        return None;
    }
    Some(format!(
        "{SCENE} {REGION}: waited {} ms of {} ms frame time ({}) for Jolt job pool {pool_index} of {job_pools} (one physics update at a time per pool) - raise [Jolt] JobPools",
        fmt_0(wait_ms),
        fmt_0(frame_ms),
        fmt_pct(wait_ms / frame_ms)
    ))
}

fn threads_how(stats: &Counts) -> String {
    match stats.source {
        ThreadSource::Set => format!(
            "set by [Jolt] ThreadCount = {}, all pools together",
            stats.job_threads
        ),
        ThreadSource::Deterministic => "one thread, [Jolt] DeterministicMode".to_string(),
        ThreadSource::Automatic => format!(
            "automatic: each pool's share of the processors less one, at most {AUTO_MAX_THREADS} per pool"
        ),
    }
}

fn pools_startup(stats: &Counts) -> String {
    let pools = if stats.job_pools == 1 {
        "pool"
    } else {
        "pools"
    };
    let threads = if stats.threads_per_pool == 1 {
        "thread"
    } else {
        "threads"
    };
    format!(
        "{} {pools} x {} worker {threads} ({}); one physics update at a time per pool (process-wide).",
        stats.job_pools,
        stats.threads_per_pool,
        threads_how(stats)
    )
}

fn pools_in_use(stats: &Counts) -> String {
    match stats.limited_by {
        None => format!("{}, as [Jolt] JobPools asks", stats.job_pools),
        Some(reason) => format!(
            "{} of the {} [Jolt] JobPools asks for: {reason}",
            stats.job_pools, stats.pools_requested
        ),
    }
}

fn resolve_pools(requested: i32) -> i32 {
    if requested <= 0 {
        1
    } else {
        requested.clamp(1, MAX_JOB_POOLS)
    }
}

fn pool_limit_reason(requested: i32) -> Option<&'static str> {
    // An unrecorded native is not safe for more than one pool, so the module runs one.
    if 1 == resolve_pools(requested) {
        None
    } else {
        Some(
            "the loaded joltc (a build this module has no record of) is not safe for more than one job pool: CharacterVirtual's scratch calls share one process-wide allocator, and two physics updates at once would stop the process",
        )
    }
}

fn pool_limit_warning(requested: i32) -> Option<String> {
    let reason = pool_limit_reason(requested)?;
    Some(format!(
        "[Jolt] JobPools = {}, but the module runs ONE job pool: {reason}. Regions take turns on that pool. More than one pool needs character calls that take an allocator; set [Jolt] JobPools = 1.",
        resolve_pools(requested)
    ))
}

fn metrics_command(after_step: bool) -> String {
    let report = if after_step {
        format!(
            "{METRICS} process RSS=# MB, threads=#, regions=1 | {REGION}: step~{}ms (last {}), active=4, initRSSd={}MB, steps=1 | whole-process step-sum~{}ms | TempAllocator high-water/malloc-fallback: N/A (needs native counter)",
            fmt_2(2.5),
            fmt_2(2.5),
            fmt_1(2.0),
            fmt_2(2.5)
        )
    } else {
        format!(
            "{METRICS} process RSS=# MB, threads=#, regions=0 | whole-process step-sum~{}ms | TempAllocator high-water/malloc-fallback: N/A (needs native counter)",
            fmt_2(0.0)
        )
    };
    let interval = if after_step {
        format!(
            "{METRICS} last {}s | {REGION}: heartbeats=1, heartbeat max={}ms, step max={}ms, pool waits=2 total={}ms max={}ms held by South, lock waits=1 total={}ms max={}ms, heartbeat gap max={}ms (frame {}ms), ray casts refused script=7 simulator=8",
            fmt_1(30.001),
            fmt_2(2.5),
            fmt_2(1.5),
            fmt_1(4.0),
            fmt_2(3.25),
            fmt_1(0.5),
            fmt_2(0.5),
            fmt_1(12.0),
            fmt_1(90.0)
        )
    } else {
        format!(
            "{METRICS} no interval has finished yet (one closes about every {INTERVAL_SECONDS} s)"
        )
    };
    format!("{SCENE} --- region '{REGION}' ---\n{report}\n{interval}")
}

fn metrics_init() -> String {
    format!(
        "{METRICS} region '{REGION}': backend-init RSS delta = {} MB; process threads now = #.",
        fmt_1(2.0)
    )
}

fn charframe(step: i64, secs: Option<i32>) -> String {
    let secs = secs.unwrap_or(20);
    let until = step + (f64::from(secs) / FRAME_STEP).ceil() as i64;
    // The command sets the flag. TraceCharFrame keeps it on the until step and
    // clears it on the next step. No avatar is logged.
    let trace_command = true;
    let trace_at_until = window_flag(until, until, trace_command);
    let trace_past = window_flag(until + 1, until, trace_command);
    format!(
        "until {until}\ntrace_command {}\ntrace_at_until {}\ntrace_past {}\n{SCENE} --- region '{REGION}' ---\n{SCENE} [charframe]+[charjump] on for ~{secs}s (until step {until}). Walk/jump now; trace goes to the log at Debug.",
        bool_word(trace_command),
        bool_word(trace_at_until),
        bool_word(trace_past)
    )
}

fn window_flag(step: i64, until: i64, flag: bool) -> bool {
    step <= until && flag
}

fn bool_word(value: bool) -> &'static str {
    if value { "true" } else { "false" }
}

fn fixed_steps(rate_hz: f32, frame: Option<f64>) -> Steps {
    // The capacity line describes one sample heartbeat. It is not a frame that
    // dropped time, so it does not report `physics.steps-per-frame`.
    let Ok(accumulator) = SubstepAccumulator::new(rate_hz) else {
        return Steps::Fixed {
            rate_hz,
            taken: 0,
            capped: 0,
        };
    };
    let (taken, capped) = sample_steps(accumulator.rate_hz(), frame);
    Steps::Fixed {
        rate_hz: accumulator.rate_hz(),
        taken,
        capped,
    }
}

/// The step count [`SubstepAccumulator::advance`] would return for `frame`,
/// without reporting the cap. `None` is the deterministic line: no frame yet.
fn sample_steps(rate_hz: f32, frame: Option<f64>) -> (i64, i64) {
    let Some(frame) = frame else {
        return (0, 0);
    };
    if !frame.is_finite() || frame <= 0.0 {
        return (0, 0);
    }
    let step = 1.0 / f64::from(rate_hz);
    let whole = (frame / step + 1e-9).floor();
    if whole > f64::from(MAX_STEPS_PER_FRAME) {
        (i64::from(MAX_STEPS_PER_FRAME), 1)
    } else {
        (whole as i64, 0)
    }
}

fn usage_unknown() -> String {
    format!("{SCENE} --- region '{REGION}' ---\nUsage: {USAGE}")
}

fn text_or_null(value: Option<String>) -> String {
    value.unwrap_or_else(|| "null".to_string())
}

fn error_name(stats: &Counts) -> String {
    let mut names = Vec::new();
    if stats.manifold {
        names.push("ManifoldCacheFull");
    }
    if stats.body_pair {
        names.push("BodyPairCacheFull");
    }
    if stats.contact {
        names.push("ContactConstraintsFull");
    }
    if names.is_empty() {
        "None".to_string()
    } else {
        names.join(", ")
    }
}

fn ray_budget(budget: &RayBudget) -> String {
    format!(
        "made={} refused={} cutShort={} ms total={}",
        budget.casts,
        budget.refused,
        budget.cut_short,
        fmt_1(budget.ms_total)
    )
}

fn fmt_0(value: f64) -> String {
    format!("{}", value.round() as i64)
}

fn fmt_1(value: f64) -> String {
    format!("{:.1}", (value * 10.0).round() / 10.0)
}

fn fmt_2(value: f64) -> String {
    format!("{:.2}", (value * 100.0).round() / 100.0)
}

fn fmt_hash(value: f32) -> String {
    let mut text = fmt_2(f64::from(value));
    while text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    text
}

fn fmt_pct(value: f64) -> String {
    format!("{}%", fmt_0(value * 100.0))
}

fn zero_ray() -> RayBudget {
    RayBudget {
        casts: 0,
        refused: 0,
        cut_short: 0,
        ms_total: 0.0,
    }
}

fn quiet() -> Counts {
    Counts {
        rejected_non_finite: 0,
        ray_casts: 0,
        ray_refused: 0,
        ray_cut: 0,
        ray_ms: 0.0,
        ray_ms_max: 0.0,
        script: zero_ray(),
        simulator: zero_ray(),
        manifold_steps: 0,
        body_pair_steps: 0,
        contact_steps: 0,
        manifold: false,
        body_pair: false,
        contact: false,
        refused: 0,
        live: 4,
        active: 2,
        max_bodies: 1024,
        max_pairs: 8,
        max_contacts: 16,
        characters: 1,
        ring: 64,
        dropped: 0,
        job_threads: 2,
        job_pools: 1,
        threads_per_pool: 2,
        source: ThreadSource::Automatic,
        pool_index: 0,
        gate_waits: 0,
        gate_ms: 0.0,
        gate_ms_max: 0.0,
        peak_inside: 1,
        fair: false,
        pools_requested: 1,
        limited_by: None,
        lock_waits: 0,
        lock_ms: 0.0,
        lock_ms_max: 0.0,
    }
}

fn busy(limited: Option<&'static str>) -> Counts {
    Counts {
        rejected_non_finite: 3,
        ray_casts: 6,
        ray_refused: 1,
        ray_cut: 1,
        ray_ms: 2.0,
        ray_ms_max: 1.25,
        script: RayBudget {
            casts: 4,
            refused: 1,
            cut_short: 0,
            ms_total: 1.5,
        },
        simulator: RayBudget {
            casts: 2,
            refused: 0,
            cut_short: 1,
            ms_total: 0.5,
        },
        manifold_steps: 2,
        body_pair_steps: 0,
        contact_steps: 5,
        manifold: true,
        body_pair: false,
        contact: true,
        refused: 3,
        live: 10,
        active: 7,
        max_bodies: 1024,
        max_pairs: 4096,
        max_contacts: 2048,
        characters: 2,
        ring: 128,
        dropped: 9,
        job_threads: 8,
        job_pools: 1,
        threads_per_pool: 4,
        source: ThreadSource::Set,
        pool_index: 0,
        gate_waits: 6,
        gate_ms: 12.5,
        gate_ms_max: 4.5,
        peak_inside: 1,
        fair: true,
        pools_requested: 4,
        limited_by: limited,
        lock_waits: 2,
        lock_ms: 1.5,
        lock_ms_max: 1.0,
    }
}

fn deterministic() -> Counts {
    let mut stats = quiet();
    stats.source = ThreadSource::Deterministic;
    stats.job_threads = 1;
    stats.threads_per_pool = 1;
    stats.job_pools = 1;
    stats
}

fn contact_full() -> Counts {
    let mut stats = quiet();
    stats.contact_steps = 37;
    stats
}

fn manifold_refused() -> Counts {
    let mut stats = quiet();
    stats.manifold_steps = 2;
    stats.refused = 3;
    stats
}

fn refused_only() -> Counts {
    let mut stats = quiet();
    stats.refused = 3;
    stats
}

fn all_flags() -> Counts {
    let mut stats = quiet();
    stats.contact_steps = 4;
    stats.body_pair_steps = 5;
    stats.manifold_steps = 6;
    stats
}

impl SceneBuffers {
    fn new(body_overflow: i64, character_full: i64) -> Self {
        Self {
            body: 32,
            body_overflow,
            character: 8,
            character_full,
            contact: 16,
            contact_overflow: 1,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::jolt_console_text;
    use sha2::{Digest, Sha256};
    use std::path::PathBuf;

    #[test]
    fn console_commands_match_the_pinned_formatters() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/jolt-file/console/commands.txt");
        let text = std::fs::read_to_string(&path).expect("console fixture");
        let rest = text.strip_suffix('\n').expect("trailing newline");
        let (left, digest) = rest.rsplit_once("\ndigest ").expect("digest");
        let payload = format!("{left}\n");
        assert_eq!(payload, jolt_console_text());
        assert_eq!(digest, hex(&Sha256::digest(payload.as_bytes())));
        assert!(payload.contains("name capacity\n"));
        assert!(payload.contains("name metrics\n"));
        assert!(payload.contains("name terraintest\n"));
        assert!(payload.contains("name probe\n"));
        assert!(payload.contains("name heights\n"));
        assert!(payload.contains("name avatarstatus\n"));
        assert!(payload.contains("name charframe\n"));
        assert!(payload.contains("name sitstatus\n"));
        assert!(payload.contains("name sensortest\n"));
        assert!(payload.contains("name raytest\n"));
        assert!(payload.contains("name reloadcheck\n"));
        assert!(payload.contains("name vehiclestatus\n"));
        assert!(payload.contains("until 231\n"));
        assert!(payload.contains("trace_command true\n"));
        assert!(payload.contains("trace_at_until true\n"));
        assert!(payload.contains("trace_past false\n"));
        assert!(payload.contains("ContactConstraintsFull x37"));
        assert!(payload.contains("RSS=#"));
        assert!(payload.contains("process threads now = #"));
        assert!(payload.contains("body_queries not_called\n"));
        assert!(payload.contains("one per heartbeat"));
        assert_eq!(payload.matches("name ").count(), 12);
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().fold(String::new(), |mut text, byte| {
            text.push_str(&format!("{byte:02X}"));
            text
        })
    }
}

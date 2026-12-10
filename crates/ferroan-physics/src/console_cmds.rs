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
// MIT-licensed work.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors.
// SPDX-License-Identifier: MPL-2.0

//! `jolt` console text from fixed counts.
//!
//! One command is registered, `jolt`, with twelve read-only names
//! (`JoltScene.cs` 626–647). Capacity lines are `CapacityReport`. Metrics
//! lines are `JoltMetrics.RecordRegionInit` and `Report`. Process RSS and the
//! process thread count are masked. `Report` lists every supplied region
//! before the process sum (`JoltMetrics.cs` 172–189). `charframe` stores the
//! step window and the jump-trace flag (`JoltScene.cs` 751–759 and 2836–2874).
//! A duration token keeps its leading and trailing spaces. Terrain, probe,
//! height, avatar, sit, sensor, ray, reload and vehicle queries are later rows.
//! No command is added to the Ferroan console.

use ferroan_diag::{Kind, PHYSICS_METRICS_REGIONS, refuse};

use crate::substep::{MAX_STEPS_PER_FRAME, SubstepAccumulator};

/// `JoltScene.LogHeader` (`JoltScene.cs` 54). Shared with the sensor query
/// diagnostic, which speaks the same console.
pub(crate) const SCENE: &str = "[JOLT SCENE]";
const METRICS: &str = "[JOLT METRICS]";
const INTERVAL_SECONDS: i64 = 30;
/// Regions in one `JoltMetrics.Report`. Pin9 does not cap the dictionary.
/// A longer list is refused (`physics.metrics-regions`).
pub const MAX_METRICS_REGIONS: usize = 64;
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

/// One region's console. The charframe deadline stays after the command
/// returns. `TraceCharFrame` reads that stored step.
#[derive(Clone, Debug)]
pub struct JoltConsole {
    region: String,
    step: i64,
    char_frame_until: i64,
    char_jump_trace: bool,
}

impl JoltConsole {
    #[must_use]
    pub fn new(region: impl Into<String>) -> Self {
        Self {
            region: region.into(),
            step: 0,
            char_frame_until: -1,
            char_jump_trace: false,
        }
    }

    #[must_use]
    pub fn region(&self) -> &str {
        &self.region
    }

    /// Sets the step the charframe deadline is measured from
    /// (`JoltScene._stepCount`).
    ///
    /// [`Self::charframe`] adds the step and the deadline delta as two
    /// `long` values in unchecked context (`JoltScene.cs` 756), so a step
    /// near `i64::MAX` wraps the sum. The largest delta is about ±2.4e10
    /// steps: 20 seconds is the fallback, and an `i32` token spans
    /// ±2.1e9 seconds (fuzz finding F113). No production caller raises the
    /// step — no command is added to the Ferroan console, and the field
    /// stays at 0 — and [`Self::charframe`] adds with `wrapping_add` in
    /// every profile, so the wrap is unreachable in service.
    pub fn set_step(&mut self, step: i64) {
        self.step = step;
    }

    #[must_use]
    pub fn char_frame_until(&self) -> i64 {
        self.char_frame_until
    }

    #[must_use]
    pub fn char_jump_trace(&self) -> bool {
        self.char_jump_trace
    }

    /// `jolt charframe [secs]`. A missing or unparsable token uses 20 seconds.
    /// The deadline is kept on this console.
    ///
    /// `int.TryParse` (`JoltScene.cs` 755–757) allows leading and trailing
    /// numeric whitespace: tab, line feed, vertical tab, form feed, carriage
    /// return and space. A trailing U+0000 ends the token. U+00A0 is not
    /// whitespace, and a character after that NUL does not parse.
    pub fn charframe(&mut self, seconds: Option<&str>) -> String {
        let secs = seconds.and_then(parse_duration_seconds).unwrap_or(20);
        // C# adds the two `long` values in unchecked context
        // (`JoltScene.cs` 756), so the sum wraps in every profile.
        self.char_frame_until = self
            .step
            .wrapping_add((f64::from(secs) / FRAME_STEP).ceil() as i64);
        self.char_jump_trace = true;
        format!(
            "{SCENE} --- region '{}' ---\n{SCENE} [charframe]+[charjump] on for ~{secs}s (until step {}). Walk/jump now; trace goes to the log at Debug.",
            self.region, self.char_frame_until
        )
    }

    /// `TraceCharFrame`. A step past the stored deadline clears the jump
    /// trace. The deadline stays.
    pub fn trace_char_frame(&mut self) -> bool {
        if self.step <= self.char_frame_until {
            self.char_jump_trace
        } else {
            self.char_jump_trace = false;
            false
        }
    }
}

/// One region in `JoltMetrics.Report` (`JoltMetrics.cs` 172–189).
#[derive(Clone, Debug)]
pub struct RegionMetric {
    pub name: String,
    pub ema_ms: f64,
    pub last_ms: f64,
    pub active: i32,
    pub init_rss_mb: f64,
    pub steps: i64,
}

/// `JoltMetrics.Report` for the regions the caller supplies, in that order.
/// Each region is one row before the process sum. Process RSS and the thread
/// count are masked. More than [`MAX_METRICS_REGIONS`] regions is refused.
#[must_use]
pub fn metrics_report(regions: &[RegionMetric]) -> Option<String> {
    if regions.len() > MAX_METRICS_REGIONS {
        refuse(
            PHYSICS_METRICS_REGIONS,
            Kind::Hard,
            MAX_METRICS_REGIONS as u64,
            u64::try_from(regions.len()).unwrap_or(u64::MAX),
            "physics.metrics",
        );
        return None;
    }
    Some(render_metrics_report(regions))
}

fn render_metrics_report(regions: &[RegionMetric]) -> String {
    let mut sum = 0.0;
    let mut text = format!(
        "{METRICS} process RSS=# MB, threads=#, regions={}",
        regions.len()
    );
    for region in regions {
        sum += region.ema_ms;
        text.push_str(" | ");
        text.push_str(&region.name);
        text.push_str(": step~");
        text.push_str(&fmt_2(region.ema_ms));
        text.push_str("ms (last ");
        text.push_str(&fmt_2(region.last_ms));
        text.push_str("), active=");
        text.push_str(&region.active.to_string());
        text.push_str(", initRSSd=");
        text.push_str(&fmt_1(region.init_rss_mb));
        text.push_str("MB, steps=");
        text.push_str(&region.steps.to_string());
    }
    text.push_str(" | whole-process step-sum~");
    text.push_str(&fmt_2(sum));
    text.push_str("ms | TempAllocator high-water/malloc-fallback: N/A (needs native counter)");
    text
}

/// `int.TryParse` with the default integer style. Leading and trailing numeric
/// whitespace is ignored. Trailing U+0000 bytes are ignored first, including
/// when whitespace sits before them. A NUL with a character after it, U+00A0,
/// a comma or a fraction does not parse.
fn parse_duration_seconds(text: &str) -> Option<i32> {
    let bytes = text.as_bytes();
    let mut end = bytes.len();
    while end > 0 && bytes[end - 1] == 0 {
        end -= 1;
    }
    let bytes = &bytes[..end];
    let mut start = 0;
    end = bytes.len();
    while start < end && is_numeric_white(bytes[start]) {
        start += 1;
    }
    while end > start && is_numeric_white(bytes[end - 1]) {
        end -= 1;
    }
    if start == end {
        return None;
    }
    let token = std::str::from_utf8(&bytes[start..end]).ok()?;
    token.parse::<i32>().ok()
}

fn is_numeric_white(byte: u8) -> bool {
    matches!(byte, b'\t' | b'\n' | 0x0B | 0x0C | b'\r' | b' ')
}

/// Numbers a metrics line prints. Process RSS and the thread count stay masked.
#[derive(Clone, Debug)]
pub struct MetricSnapshot {
    pub regions: i32,
    pub ema_ms: f64,
    pub last_ms: f64,
    pub active: i32,
    pub init_rss_mb: f64,
    pub steps: i64,
    pub sum_ms: f64,
    pub interval: Option<MetricInterval>,
}

/// One finished metrics interval for a region.
#[derive(Clone, Debug)]
pub struct MetricInterval {
    pub seconds: f64,
    pub heartbeats: i64,
    pub heartbeat_max_ms: f64,
    pub step_max_ms: f64,
    pub pool_waits: i64,
    pub pool_ms: f64,
    pub pool_max_ms: f64,
    pub held_by: &'static str,
    pub lock_waits: i64,
    pub lock_ms: f64,
    pub lock_max_ms: f64,
    pub gap_max_ms: f64,
    pub frame_ms: f64,
    pub script_refused: i64,
    pub simulator_refused: i64,
}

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
    let region = "North";
    let mut cases = Vec::new();
    cases.push(("register", register_text()));
    cases.push((
        "capacity-quiet",
        render(
            region,
            &quiet(),
            SceneBuffers::new(0, 0),
            Steps::Heartbeat,
            None,
        ),
    ));
    let limited = pool_limit_reason(4);
    cases.push((
        "capacity-busy",
        render(
            region,
            &busy(limited),
            SceneBuffers::new(8, 2),
            fixed_steps(45.0, Some(100.0)),
            Some("fixed-interval"),
        ),
    ));
    cases.push((
        "capacity-deterministic",
        render(
            region,
            &deterministic(),
            SceneBuffers::new(1, 0),
            fixed_steps(11.5, None),
            None,
        ),
    ));
    let base = quiet();
    cases.push((
        "warning-none",
        text_or_null(warning(region, &base, &base, 10.0)),
    ));
    cases.push((
        "warning-contact",
        text_or_null(warning(region, &base, &contact_full(), 10.0)),
    ));
    cases.push((
        "warning-manifold-refused",
        text_or_null(warning(region, &base, &manifold_refused(), 10.0)),
    ));
    cases.push((
        "warning-refused",
        text_or_null(warning(region, &base, &refused_only(), 10.0)),
    ));
    cases.push((
        "warning-all-flags",
        text_or_null(warning(region, &base, &all_flags(), 10.0)),
    ));
    cases.push(("gate-under", text_or_null(gate(region, 39.0, 200.0, 0, 1))));
    cases.push(("gate-edge", text_or_null(gate(region, 40.0, 200.0, 0, 1))));
    cases.push(("gate-over", text_or_null(gate(region, 50.0, 200.0, 1, 2))));
    cases.push(("gate-no-frame", text_or_null(gate(region, 50.0, 0.0, 0, 1))));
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
    cases.push(("metrics-before", metrics_command(region, &metrics_before())));
    cases.push(("metrics-init", metrics_init(region, 2.0)));
    cases.push(("metrics-after", metrics_command(region, &metrics_after())));
    cases.push(("metrics-two", two_region_report()));
    cases.push(("charframe-default", charframe_record(region, 10, None).0));
    cases.push(("charframe-one", charframe_record(region, 0, Some("1")).0));
    cases.push(("charframe-bad", charframe_record(region, 4, Some("nope")).0));
    cases.push(("charframe-zero", charframe_record(region, 7, Some("0")).0));
    cases.push((
        "charframe-negative",
        charframe_record(region, 100, Some("-5")).0,
    ));
    cases.push((
        "charframe-spaced",
        charframe_record(region, 10, Some(" 2 ")).0,
    ));
    cases.push(("charframe-nul", charframe_record(region, 10, Some("2\0")).0));
    cases.push((
        "charframe-nul-before-end",
        charframe_record(region, 10, Some("2 \0")).0,
    ));
    cases.push((
        "charframe-nul-then-space",
        charframe_record(region, 10, Some("2\0 ")).0,
    ));
    cases.push(("usage-unknown", usage_unknown(region)));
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

fn render(
    region: &str,
    stats: &Counts,
    buffers: SceneBuffers,
    steps: Steps,
    interval: Option<&str>,
) -> String {
    let mut text = String::new();
    let line = |text: &mut String, row: String| {
        text.push_str(&row);
        text.push('\n');
    };
    line(&mut text, format!("{SCENE} capacity for '{region}':"));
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

fn warning(region: &str, prev: &Counts, cur: &Counts, seconds: f64) -> Option<String> {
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
    let mut text = format!("{SCENE} {region}:");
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

fn gate(
    region: &str,
    wait_ms: f64,
    frame_ms: f64,
    pool_index: i32,
    job_pools: i32,
) -> Option<String> {
    if frame_ms <= 0.0 || wait_ms <= GATE_FRACTION * frame_ms {
        return None;
    }
    Some(format!(
        "{SCENE} {region}: waited {} ms of {} ms frame time ({}) for Jolt job pool {pool_index} of {job_pools} (one physics update at a time per pool) - raise [Jolt] JobPools",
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

fn metrics_before() -> MetricSnapshot {
    MetricSnapshot {
        regions: 0,
        ema_ms: 0.0,
        last_ms: 0.0,
        active: 0,
        init_rss_mb: 0.0,
        steps: 0,
        sum_ms: 0.0,
        interval: None,
    }
}

fn metrics_after() -> MetricSnapshot {
    MetricSnapshot {
        regions: 1,
        ema_ms: 2.5,
        last_ms: 2.5,
        active: 4,
        init_rss_mb: 2.0,
        steps: 1,
        sum_ms: 2.5,
        interval: Some(MetricInterval {
            seconds: 30.001,
            heartbeats: 1,
            heartbeat_max_ms: 2.5,
            step_max_ms: 1.5,
            pool_waits: 2,
            pool_ms: 4.0,
            pool_max_ms: 3.25,
            held_by: "South",
            lock_waits: 1,
            lock_ms: 0.5,
            lock_max_ms: 0.5,
            gap_max_ms: 12.0,
            frame_ms: 90.0,
            script_refused: 7,
            simulator_refused: 8,
        }),
    }
}

fn two_region_report() -> String {
    render_metrics_report(&[
        RegionMetric {
            name: "North".to_string(),
            ema_ms: 2.5,
            last_ms: 2.5,
            active: 4,
            init_rss_mb: 2.0,
            steps: 1,
        },
        RegionMetric {
            name: "South".to_string(),
            ema_ms: 1.0,
            last_ms: 1.0,
            active: 1,
            init_rss_mb: 4.0,
            steps: 1,
        },
    ])
}

fn metrics_command(region: &str, snap: &MetricSnapshot) -> String {
    let samples = if snap.regions == 0 {
        Vec::new()
    } else {
        vec![RegionMetric {
            name: region.to_string(),
            ema_ms: snap.ema_ms,
            last_ms: snap.last_ms,
            active: snap.active,
            init_rss_mb: snap.init_rss_mb,
            steps: snap.steps,
        }]
    };
    let report = render_metrics_report(&samples);
    let interval = match &snap.interval {
        Some(row) => format!(
            "{METRICS} last {}s | {region}: heartbeats={}, heartbeat max={}ms, step max={}ms, pool waits={} total={}ms max={}ms held by {}, lock waits={} total={}ms max={}ms, heartbeat gap max={}ms (frame {}ms), ray casts refused script={} simulator={}",
            fmt_1(row.seconds),
            row.heartbeats,
            fmt_2(row.heartbeat_max_ms),
            fmt_2(row.step_max_ms),
            row.pool_waits,
            fmt_1(row.pool_ms),
            fmt_2(row.pool_max_ms),
            row.held_by,
            row.lock_waits,
            fmt_1(row.lock_ms),
            fmt_2(row.lock_max_ms),
            fmt_1(row.gap_max_ms),
            fmt_1(row.frame_ms),
            row.script_refused,
            row.simulator_refused
        ),
        None => format!(
            "{METRICS} no interval has finished yet (one closes about every {INTERVAL_SECONDS} s)"
        ),
    };
    format!("{SCENE} --- region '{region}' ---\n{report}\n{interval}")
}

fn metrics_init(region: &str, rss_mb: f64) -> String {
    format!(
        "{METRICS} region '{region}': backend-init RSS delta = {} MB; process threads now = #.",
        fmt_1(rss_mb)
    )
}

/// The command, then `TraceCharFrame` on the stored deadline and the next
/// step. The deadline remains on the returned console.
fn charframe_record(region: &str, step: i64, seconds: Option<&str>) -> (String, JoltConsole) {
    let mut console = JoltConsole::new(region);
    console.set_step(step);
    let spoken = console.charframe(seconds);
    let until = console.char_frame_until();
    let trace_command = console.char_jump_trace();
    console.set_step(until);
    let trace_at_until = console.trace_char_frame();
    console.set_step(until + 1);
    let trace_past = console.trace_char_frame();
    let text = format!(
        "until {until}\ntrace_command {}\ntrace_at_until {}\ntrace_past {}\n{spoken}",
        bool_word(trace_command),
        bool_word(trace_at_until),
        bool_word(trace_past)
    );
    (text, console)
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

fn usage_unknown(region: &str) -> String {
    format!("{SCENE} --- region '{region}' ---\nUsage: {USAGE}")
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
    use super::{
        MetricInterval, MetricSnapshot, RegionMetric, charframe_record, jolt_console_text,
        metrics_command, metrics_report,
    };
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

        let (north, north_window) = charframe_record("North", 10, None);
        let (south, south_window) = charframe_record("South", 3, Some("2"));
        assert_ne!(north, south);
        assert!(south.contains("region 'South'"));
        assert_eq!(north_window.char_frame_until(), 231);
        assert_ne!(
            north_window.char_frame_until(),
            south_window.char_frame_until()
        );
        assert!(!north_window.char_jump_trace());
        assert_eq!(north_window.region(), "North");
        assert_eq!(south_window.region(), "South");

        let quiet = metrics_command("North", &metrics_before_view());
        let east = metrics_command(
            "East",
            &MetricSnapshot {
                regions: 1,
                ema_ms: 9.0,
                last_ms: 8.0,
                active: 2,
                init_rss_mb: 1.0,
                steps: 3,
                sum_ms: 9.0,
                interval: Some(MetricInterval {
                    seconds: 12.0,
                    heartbeats: 4,
                    heartbeat_max_ms: 1.0,
                    step_max_ms: 1.0,
                    pool_waits: 0,
                    pool_ms: 0.0,
                    pool_max_ms: 0.0,
                    held_by: "East",
                    lock_waits: 0,
                    lock_ms: 0.0,
                    lock_max_ms: 0.0,
                    gap_max_ms: 1.0,
                    frame_ms: 90.0,
                    script_refused: 0,
                    simulator_refused: 1,
                }),
            },
        );
        assert_ne!(quiet, east);
        assert!(east.contains("region 'East'"));
        assert!(east.contains("step~9.00ms"));
        assert!(quiet.contains("regions=0"));

        let two = metrics_report(&[
            RegionMetric {
                name: "North".to_string(),
                ema_ms: 2.5,
                last_ms: 2.5,
                active: 4,
                init_rss_mb: 2.0,
                steps: 1,
            },
            RegionMetric {
                name: "South".to_string(),
                ema_ms: 1.0,
                last_ms: 1.0,
                active: 1,
                init_rss_mb: 4.0,
                steps: 1,
            },
        ]);
        let two = two.expect("two regions");
        let north = two.find("North:").expect("north row");
        let south = two.find("South:").expect("south row");
        let sum = two.find("whole-process step-sum").expect("process sum");
        assert!(north < sum);
        assert!(south < sum);
        assert!(two.contains("regions=2"));
        assert!(payload.contains(&two));

        let (spaced, spaced_window) = charframe_record("North", 10, Some(" 2 "));
        assert!(spaced.contains("until 33\n"));
        assert!(spaced.contains("~2s"));
        assert!(!spaced.contains("~20s"));
        assert_eq!(spaced_window.char_frame_until(), 33);
        assert!(!spaced_window.char_jump_trace());
        let (padded, _) = charframe_record("North", 10, Some("\t2\n"));
        assert!(padded.contains("~2s"));
        let (nbsp, _) = charframe_record("North", 10, Some("\u{00A0}2"));
        assert!(nbsp.contains("~20s"));
        let (nul, nul_window) = charframe_record("North", 10, Some("2\0"));
        assert!(nul.contains("until 33\n"));
        assert!(nul.contains("~2s"));
        assert_eq!(nul_window.char_frame_until(), 33);
        let (nul_space, _) = charframe_record("North", 10, Some("2 \0"));
        assert!(nul_space.contains("until 33\n"));
        assert!(nul_space.contains("~2s"));
        let (space_after, space_window) = charframe_record("North", 10, Some("2\0 "));
        assert!(space_after.contains("until 231\n"));
        assert!(space_after.contains("~20s"));
        assert_eq!(space_window.char_frame_until(), 231);

        let mut too_many = Vec::new();
        for index in 0..=super::MAX_METRICS_REGIONS {
            too_many.push(RegionMetric {
                name: format!("R{index}"),
                ema_ms: 0.0,
                last_ms: 0.0,
                active: 0,
                init_rss_mb: 0.0,
                steps: 0,
            });
        }
        assert!(metrics_report(&too_many).is_none());
        let report = ferroan_diag::render();
        assert!(
            report.contains(
                "limit physics.metrics-regions hard refuse configured=64 observed=65 route=physics.metrics"
            ),
            "{report}"
        );
        let metrics = ferroan_diag::metrics();
        assert!(
            metrics.contains(
                "ferroan_limit_hits_total{limit=\"physics.metrics-regions\",action=\"refuse\"}"
            ),
            "{metrics}"
        );
        too_many.pop();
        assert!(metrics_report(&too_many).is_some());
    }

    /// F113: the recorded input (`70617273650a`, "parse\n") does not parse
    /// as a number, so the handler falls back to 20 seconds
    /// (`JoltScene.cs` 755–757). The deadline delta is
    /// `ceil(20 / 0.0908) = 221` steps, and with the step at `i64::MAX`
    /// the C# add wraps: `JoltScene.cs` 756 adds two `long` values in
    /// unchecked context, so `i64::MAX + 221` answers
    /// `-9_223_372_036_854_775_588`. The deadline addition is an explicit
    /// wrapping add in every profile, so this test asserts the wrapped
    /// deadline in every profile. No production caller raises the step (no
    /// command is added to the Ferroan console).
    #[test]
    fn f113_charframe_deadline_wraps_on_overflow() {
        // The delta derivation, from the C# constants: 20 s is the fallback
        // (JoltScene.cs 755) and 0.0908 the step seconds (756).
        assert_eq!((20.0f64 / 0.0908).ceil() as i64, 221);
        let mut console = super::JoltConsole::new("North");
        console.set_step(i64::MAX);
        console.charframe(str::from_utf8(b"parse\n").ok());
        assert_eq!(console.char_frame_until(), -9_223_372_036_854_775_588);
    }

    fn metrics_before_view() -> MetricSnapshot {
        MetricSnapshot {
            regions: 0,
            ema_ms: 0.0,
            last_ms: 0.0,
            active: 0,
            init_rss_mb: 0.0,
            steps: 0,
            sum_ms: 0.0,
            interval: None,
        }
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().fold(String::new(), |mut text, byte| {
            text.push_str(&format!("{byte:02X}"));
            text
        })
    }
}

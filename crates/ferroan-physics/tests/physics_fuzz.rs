// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Q108b (P3.29b): a deterministic, bounded fuzz of the native body-create
//! boundary.
//!
//! Two production surfaces create a body in the native scene, and both take a
//! position and a half extent from their caller:
//!
//! * [`Physics::create_placed`], which stores a [`PlacedBody`] on the
//!   create-time step owner. The owner's world opens on the first insert and
//!   the box goes to `FlagWorld::add_box`, which reports `physics.body-finite`
//!   and refuses before the native call.
//! * [`Physics::add_scene_box`], which puts one wood box in the region scene
//!   the heartbeat steps. That scene refuses a non-finite descriptor a layer
//!   up and answers `NativeError::Bounds` before it reaches the world, on a
//!   wider rule than the world's: it covers the box's gravity factor too.
//!
//! Two more paths reach the same rule, one seating the prims the frame restores
//! and one handing a seated part a value from a script:
//!
//! * [`Physics::sync_scene_prims`], where the frame's restored prims enter the
//!   same scene, and [`Physics::recook_scene_prims`], where a part the frame
//!   resized enters it. Those refuse on the pin's whole `NonFiniteGuard` rule
//!   for a part — a position, an orientation and a size — which is wider than
//!   the create descriptor's six floats, so they report `physics.prim-finite`
//!   and not `physics.body-finite`
//!   ([`the_scene_path_reports_a_refused_prim_input`] below).
//! * The five script-value setters, which take a scalar, a spin and a gravity
//!   modifier and refuse on the same whole rule
//!   ([`the_script_value_setters_report_a_refused_value`] below).
//!
//! The contract all four owe is the pin's, and it is quoted rather than
//! invented here. Pin9 `CreateBody` refuses a descriptor whose position is not
//! finite before it builds any creation settings (`JoltPhysicsBackend.cs`
//! 2066-2070, with `IsFinite` at 2033); the size rule is
//! `NonFiniteGuard.OkSize`, "a prim size: finite and strictly positive on
//! every axis" (`NonFiniteGuard.cs` 52-53), applied at the size setter
//! (`JoltPrim.cs` 1146), and the position, orientation, velocity and scalar
//! setters apply `NonFiniteGuard.Ok` (1051, 1071, 1576, 1599 and 1297, 1387,
//! 1397, 1441). A create past the configured table is refused and counted
//! rather than recorded as a live handle (`JoltPhysicsBackend.cs` 2131-2138).
//! [`pin_verdict`] below is that rule transcribed, and every expectation in
//! this file comes from it or from the limit ids the refusals report.
//!
//! Every input comes from [`Rng`] seeded with a fixed constant, or from the
//! literal table [`EDGE_BITS`], so a failure names the same input on every
//! machine and in every profile. The iteration counts are fixed and the values
//! are short, so the file runs in `cargo test` in well under a second per
//! surface. No case measures wall time: the loop's own budget is the iteration
//! count, and a hang is caught by the `timeout` around the run rather than by
//! an assertion that would fail on a loaded host.
//!
//! The contract on every input is the one AGENTS.md section 6 states: the call
//! returns, it does not panic, a descriptor the pin refuses is refused here
//! before the native call and leaves its readout, and the stored count never
//! passes the configured table.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Mutex, MutexGuard, OnceLock};

use ferroan_config::Config;
use ferroan_physics::{
    AnalyticShape, FlagBody, NativeError, Physics, PlacedBody, PrimDynamics, ScenePrim,
    ScenePrimShape,
};

/// Iterations of the seeded descriptor fuzz on each surface. Fixed, so a run
/// is reproducible.
const DESCRIPTOR_ITERATIONS: usize = 512;
/// The table the oversize phase configures. The step owner seats exactly this
/// many boxes; the region scene seats one fewer, because it holds a terrain
/// slot whether or not `SetTerrain` has run (`physics.scene-bodies`).
const OVERSIZE_TABLE: u32 = 8;
/// The table the descriptor fuzzes run against, large enough that the cap is
/// never what refuses a case there.
const DESCRIPTOR_TABLE: u32 = 1_024;

/// The bit patterns the adversarial values are drawn from. Every one is a
/// value the pin's guard has to decide on: the two NaNs, the two infinities,
/// the two extremes, signed zero, the smallest subnormal, and finite values
/// either side of the range a real prim lives in.
const EDGE_BITS: &[u32] = &[
    0x7FC0_0000, // quiet NaN
    0xFFC0_0000, // negative quiet NaN
    0x7F80_0000, // +infinity
    0xFF80_0000, // -infinity
    0x7F7F_FFFF, // f32::MAX
    0xFF7F_FFFF, // -f32::MAX
    0x0000_0000, // +0
    0x8000_0000, // -0
    0x0000_0001, // smallest subnormal
    0x3F80_0000, // 1
    0x4000_0000, // 2
    0x4B7F_FFFF, // 1.6e7
    0x7F7F_FFFE, // one below f32::MAX
    0x3380_0000, // 5.9e-8
    0x0080_0000, // 1.2e-38
];

/// One component of a descriptor, named for the failure message. `half`
/// selects the half extent rather than the position, so the six lanes cover
/// every component [`pin_verdict`] reads.
const LANES: [(&str, usize, bool); 6] = [
    ("position.x", 0, false),
    ("position.y", 1, false),
    ("position.z", 2, false),
    ("half.x", 0, true),
    ("half.y", 1, true),
    ("half.z", 2, true),
];

/// xorshift64* over a fixed seed. No dependency, no clock, no thread id.
struct Rng(u64);

impl Rng {
    const fn new(seed: u64) -> Self {
        Self(seed | 1)
    }

    fn next_u64(&mut self) -> u64 {
        let mut word = self.0;
        word ^= word >> 12;
        word ^= word << 25;
        word ^= word >> 27;
        self.0 = word;
        word.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// A value in `0..n`. `n` must not be zero.
    fn below(&mut self, n: usize) -> usize {
        debug_assert!(n > 0);
        (self.next_u64() % n as u64) as usize
    }

    /// One f32: an [`EDGE_BITS`] pattern three times in four, arbitrary bits
    /// otherwise. Arbitrary bits are what find the NaN payloads and the
    /// subnormals the table does not name.
    fn float(&mut self) -> f32 {
        let bits = if self.next_u64().is_multiple_of(4) {
            self.next_u64() as u32
        } else {
            EDGE_BITS[self.below(EDGE_BITS.len())]
        };
        f32::from_bits(bits)
    }

    fn vec3(&mut self) -> [f32; 3] {
        [self.float(), self.float(), self.float()]
    }

    /// Four components, for an orientation: the same draws as [`Self::vec3`],
    /// so a rotation meets the edge table's rate of values that are not
    /// numbers. The create descriptor carries no orientation, so this is for
    /// the scene's parts alone.
    fn vec4(&mut self) -> [f32; 4] {
        [self.float(), self.float(), self.float(), self.float()]
    }
}

/// The pin's verdict on one create descriptor: whether the position and the
/// half extents may reach Jolt.
///
/// The position half is `NonFiniteGuard.Ok(Vector3)` — every component
/// finite — which is what `CreateBody` tests before it builds any settings
/// (`JoltPhysicsBackend.cs` 2066 and 2033). The size half is
/// `NonFiniteGuard.OkSize(Vector3)` — finite and strictly positive on every
/// axis (`NonFiniteGuard.cs` 52-53). A Ferroan `PlacedBody` carries the
/// position and the half extents together, so a create is admissible only when
/// both halves hold.
///
/// This is the reference the fuzz compares against. It is transcribed from the
/// pin, not from Ferroan's own code, and not by decoding a generated input.
fn pin_verdict(position: [f32; 3], half: [f32; 3]) -> bool {
    let position_ok = position.iter().all(|value| value.is_finite());
    let size_ok = half.iter().all(|value| value.is_finite() && *value > 0.0);
    position_ok && size_ok
}

/// The current value of one `ferroan_limit_hits_total` counter — the same
/// reading `crate::terrain::test_refusals` takes inside the crate. An
/// integration test has to parse the metrics itself.
fn limit_hits(id: &str) -> u64 {
    let needle = format!("ferroan_limit_hits_total{{limit=\"{id}\",action=\"refuse\"}} ");
    ferroan_diag::metrics()
        .lines()
        .find_map(|line| line.strip_prefix(&needle)?.parse().ok())
        .unwrap_or(0)
}

/// One lock for every test in this binary that reads a refusal counter, so the
/// counts do not race: cargo runs one binary's tests in parallel and these
/// counters are process-global.
fn refusal_lock() -> MutexGuard<'static, ()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn flags() -> FlagBody {
    FlagBody {
        physical: true,
        phantom: false,
        volume_detect: false,
        selected: false,
        kinematic: false,
    }
}

fn worker(max_bodies: u32) -> Physics {
    let ini = format!("[Startup]\nphysics = Jolt\n[Jolt]\nMaxBodies = {max_bodies}\n");
    let config = Config::parse(&ini).expect("the ini this file writes parses");
    Physics::start(&config, 1.0 / 45.0).expect("the physics thread starts")
}

/// A descriptor the pin admits and every engine here can cook: a half-metre
/// box at a real position. The positive control. Without it the refusals below
/// could all be satisfied by a boundary that refuses everything.
const ADMISSIBLE_POSITION: [f32; 3] = [128.0, 128.0, 30.0];
const ADMISSIBLE_HALF: [f32; 3] = [0.5, 0.5, 0.5];
/// The identity orientation, and the admissible control for the scene's parts.
const ADMISSIBLE_ROTATION: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

/// The captured capacity recording, case `capacity`: the C# oracle's two-body
/// table, written by `tools/jolt-config-oracle/SettingsOracle.cs` and read by
/// the crate's own capacity test against `physics.scene-bodies`. The scene's
/// seat count in [`an_oversize_create_is_refused_and_reported`] is derived
/// from this capture rather than from the code under test, so a change to the
/// reservation fails here instead of moving the expectation with it.
const CAPACITY_RECORDING: &str = include_str!("../../../fixtures/jolt-record/scene-settings.txt");

/// One `key value…` field of a recorded case, the same lookup the crate's own
/// fixture readers use. An absent key yields the empty string, and every
/// caller below parses what it gets or fails.
fn recorded_word<'a>(text: &'a str, key: &str) -> &'a str {
    text.lines()
        .find_map(|line| {
            line.split_once(' ')
                .filter(|(name, _)| *name == key)
                .map(|(_, value)| value)
        })
        .unwrap_or_default()
}

/// The seat offset the capture demonstrates, as `stored - max_bodies`.
///
/// The recorded case holds a two-body table in which the terrain takes one
/// slot and exactly one of three attempted boxes is stored, so the offset is
/// minus one. The three counts are checked against each other here rather
/// than trusted: `live` counts the terrain slot and the stored boxes,
/// `failures` counts the creates the table refused, and the two together must
/// account for the three the oracle attempted. A recording that stopped
/// demonstrating the rule fails this function instead of feeding an offset to
/// the assertion below.
fn recorded_seat_offset() -> i64 {
    let case = CAPACITY_RECORDING
        .split("case capacity\n")
        .nth(1)
        .expect("the capacity recording holds a capacity case");
    let max_bodies: i64 = recorded_word(case, "max_bodies")
        .parse()
        .expect("the recorded max_bodies is a number");
    // `boxes live N failures M missing false`
    let field = recorded_word(case, "boxes");
    let words: Vec<&str> = field.split_whitespace().collect();
    // Checked before indexing, so a recording whose `boxes` field is shorter
    // than this function reads reports its own text and length instead of
    // panicking on an index. The capture is a committed file and `include_str!`
    // bakes it in, so the branch is proved by shortening the field in the
    // worktree and restoring the file byte-identically, not by the suite passing.
    assert!(
        words.len() > 3,
        "the capacity recording's `boxes` field is not `live N failures M missing ...` \
         and holds {} words: {field:?}",
        words.len()
    );
    let live: i64 = words[1]
        .parse()
        .expect("the recorded live count is a number");
    let refused: i64 = words[3]
        .parse()
        .expect("the recorded failure count is a number");
    let stored = live - 1;
    assert_eq!(
        3,
        stored + refused,
        "the capture's three attempted boxes are unaccounted for: {live} live \
         and {refused} refused"
    );
    stored - max_bodies
}

/// The placed path: `create_placed` stores on the step owner, whose world
/// opens on the first insert and hands the box to `FlagWorld::add_box`.
#[test]
fn the_placed_create_refuses_what_the_pin_refuses() {
    let _lock = refusal_lock();
    let worker = worker(DESCRIPTOR_TABLE);
    let reported_before = limit_hits("physics.body-finite");

    // The positive control first: an admissible descriptor is stored and takes
    // a native body id.
    let stored = worker
        .create_placed(PlacedBody {
            flags: flags(),
            position: ADMISSIBLE_POSITION,
            half: ADMISSIBLE_HALF,
        })
        .expect("an admissible create is not refused");
    assert!(stored.changed, "the admissible control stored nothing");
    let views = worker.placed_views().expect("the stored views");
    assert_eq!(1, views.len(), "the control is the only stored body");
    assert_ne!(u32::MAX, views[0].id, "the control took no native body id");

    let mut rng = Rng::new(0x0001_080B_D1E5);
    let mut refused_by_the_bound = 0usize;
    let mut admitted = 0usize;
    for iteration in 0..DESCRIPTOR_ITERATIONS {
        let position = rng.vec3();
        let half = rng.vec3();
        let admissible = pin_verdict(position, half);

        let before = limit_hits("physics.body-finite");
        let views_before = worker.placed_views().expect("the views");
        let answer = catch_unwind(AssertUnwindSafe(|| {
            worker.create_placed(PlacedBody {
                flags: flags(),
                position,
                half,
            })
        }));
        let after = limit_hits("physics.body-finite");
        let views_after = worker.placed_views().expect("the views");

        let reply = match answer {
            Ok(Ok(reply)) => reply,
            Ok(Err(refusal)) => panic!(
                "iteration {iteration}: the placed create was refused with \
                 {refusal:?} for position {position:?} half {half:?}, which is \
                 not a bound this row owns"
            ),
            Err(_) => panic!(
                "iteration {iteration}: the placed create panicked for position \
                 {position:?} half {half:?}"
            ),
        };

        assert!(
            views_after.len() <= views_before.len() + 1,
            "iteration {iteration}: one create stored {} bodies",
            views_after.len().saturating_sub(views_before.len())
        );
        assert!(
            views_after.len() <= DESCRIPTOR_TABLE as usize,
            "iteration {iteration}: the owner holds {} bodies past a {}-body \
             table",
            views_after.len(),
            DESCRIPTOR_TABLE
        );

        if admissible {
            // The pin admits it. Whatever the engine then does with an extreme
            // finite box — cook it, or refuse the cook — is not this bound, so
            // the only claim is that this bound stayed out of it.
            assert_eq!(
                before, after,
                "iteration {iteration}: physics.body-finite reported an \
                 admissible descriptor (position {position:?} half {half:?})"
            );
            admitted += 1;
        } else {
            assert_eq!(
                before + 1,
                after,
                "iteration {iteration}: the pin refuses position {position:?} \
                 half {half:?} and physics.body-finite moved by {}",
                after.saturating_sub(before)
            );
            assert!(
                !reply.changed,
                "iteration {iteration}: a descriptor the pin refuses was \
                 stored (position {position:?} half {half:?})"
            );
            assert_eq!(
                views_before.len(),
                views_after.len(),
                "iteration {iteration}: a descriptor the pin refuses took a \
                 native body (position {position:?} half {half:?})"
            );
            refused_by_the_bound += 1;
        }
    }

    assert!(
        refused_by_the_bound > 0,
        "the fuzz generated no descriptor the pin refuses, so the assertions \
         above proved nothing"
    );
    assert!(
        admitted > 0,
        "the fuzz generated no admissible descriptor, so only the control was \
         checked"
    );
    assert!(
        limit_hits("physics.body-finite") - reported_before >= refused_by_the_bound as u64,
        "the bound reported fewer refusals than the fuzz made"
    );
}

/// The region scene's wood box, `add_scene_box`. The scene refuses a
/// non-finite descriptor before it reaches the world, on a wider rule than the
/// bound's — it covers the box's gravity factor too, which every case below
/// holds at an admissible `1.0` — so the observable is the error and the
/// scene's own counts rather than the bound's counter.
#[test]
fn the_scene_box_create_refuses_what_the_pin_refuses() {
    let _lock = refusal_lock();
    let worker = worker(DESCRIPTOR_TABLE);

    // `add_scene_box` answers the index of the held box, not a count, so the
    // control is checked through the scene's own body count.
    let control = worker
        .add_scene_box(ADMISSIBLE_HALF, ADMISSIBLE_POSITION, true, 1.0)
        .expect("an admissible wood box is not refused");
    assert_eq!(0, control, "the control is the first held box");
    let counts = worker.scene_counts().expect("the scene counts");
    assert_eq!(1, counts.bodies, "the control took no body");

    let mut rng = Rng::new(0x0001_080B_D2E6);
    let mut refused = 0usize;
    let mut admitted = 0usize;
    for iteration in 0..DESCRIPTOR_ITERATIONS {
        let half = rng.vec3();
        let position = rng.vec3();
        let admissible = pin_verdict(position, half);
        let counts_before = worker.scene_counts().expect("the scene counts");

        let answer = catch_unwind(AssertUnwindSafe(|| {
            worker.add_scene_box(half, position, true, 1.0)
        }));

        let outcome = match answer {
            Ok(Ok(count)) => Ok(count),
            Ok(Err(error)) => Err(error),
            Err(_) => panic!(
                "iteration {iteration}: the wood box create panicked for \
                 position {position:?} half {half:?}"
            ),
        };

        let counts_after = worker.scene_counts().expect("the scene counts");
        assert!(
            counts_after.bodies <= DESCRIPTOR_TABLE as usize,
            "iteration {iteration}: the scene holds {} bodies past a {}-body \
             table",
            counts_after.bodies,
            DESCRIPTOR_TABLE
        );

        if admissible {
            // `Bounds` is this bound's signal, and with a table this far from
            // full the only other way to answer it is the finite check, so an
            // admissible descriptor must not draw it. A cook refusal is a
            // different outcome and is allowed.
            assert!(
                !matches!(outcome, Err(NativeError::Bounds)),
                "iteration {iteration}: the scene refused an admissible \
                 descriptor with the finite bound (position {position:?} half \
                 {half:?})"
            );
            admitted += 1;
        } else {
            assert_eq!(
                Err(NativeError::Bounds),
                outcome,
                "iteration {iteration}: the pin refuses position {position:?} \
                 half {half:?} and the scene answered {outcome:?}"
            );
            assert_eq!(
                counts_before.bodies, counts_after.bodies,
                "iteration {iteration}: a refused descriptor stored a body"
            );
            refused += 1;
        }
    }

    assert!(refused > 0, "the fuzz generated no refused descriptor");
    assert!(admitted > 0, "the fuzz generated no admissible descriptor");
}

/// Both surfaces past the configured table. Pin9 refuses the create and counts
/// the failure rather than recording a live handle for nothing
/// (`JoltPhysicsBackend.cs` 2131-2138). The two limit ids are
/// `physics.max-bodies` on the step owner and `physics.scene-bodies` in the
/// scene.
#[test]
fn an_oversize_create_is_refused_and_reported() {
    let _lock = refusal_lock();

    // The step owner's table. Its budget is `MaxBodies` itself
    // (`body_budget`), so exactly that many boxes seat.
    let owner = worker(OVERSIZE_TABLE);
    let max_bodies_before = limit_hits("physics.max-bodies");
    let mut seated = 0usize;
    let mut refusals = 0usize;
    for index in 0..(OVERSIZE_TABLE as usize + 4) {
        match owner.create_placed(PlacedBody {
            flags: flags(),
            position: [index as f32, 0.0, 30.0],
            half: ADMISSIBLE_HALF,
        }) {
            Ok(reply) if reply.changed => seated += 1,
            Ok(reply) => panic!("create {index} stored nothing and was not refused: {reply:?}"),
            Err(_) => {
                refusals += 1;
                assert!(
                    seated == OVERSIZE_TABLE as usize,
                    "create {index} was refused while the table still had room"
                );
                assert_eq!(
                    limit_hits("physics.max-bodies"),
                    max_bodies_before + refusals as u64,
                    "create {index} past the table did not report the bound"
                );
            }
        }
    }
    assert_eq!(
        OVERSIZE_TABLE as usize, seated,
        "the owner seated {} bodies, not the {} its table allows",
        seated, OVERSIZE_TABLE
    );
    assert_eq!(4, refusals, "every create past the table was not refused");
    assert_eq!(
        OVERSIZE_TABLE as usize,
        owner.placed_views().expect("the views").len(),
        "the owner holds more bodies than its table allows"
    );

    // The region scene's table. It holds a terrain slot, so it seats one fewer
    // box than `MaxBodies` and reports `physics.scene-bodies` past that.
    let scene = worker(OVERSIZE_TABLE);
    let scene_bodies_before = limit_hits("physics.scene-bodies");
    let mut placed = 0usize;
    let mut scene_refusals = 0usize;
    for index in 0..(OVERSIZE_TABLE as usize + 4) {
        match scene.add_scene_box(ADMISSIBLE_HALF, [index as f32, 0.0, 30.0], false, 1.0) {
            Ok(_) => placed += 1,
            Err(error) => {
                assert_eq!(
                    NativeError::Bounds,
                    error,
                    "the scene refused a create past its table with {error:?}"
                );
                scene_refusals += 1;
                assert_eq!(
                    limit_hits("physics.scene-bodies"),
                    scene_bodies_before + scene_refusals as u64,
                    "the scene's create {index} past the table did not report \
                     the bound"
                );
            }
        }
    }
    // The seat count is neither Ferroan's to invent nor read off the code
    // under test: the capture gives the offset the scene's table applies to
    // its configured `MaxBodies`, and the scene keeps that slot whether or
    // not `SetTerrain` has run (`docs/LIMITS.md`, `physics.scene-bodies`,
    // which cites `JoltPhysicsBackend.cs` 2131-2138 for the invalid-id
    // refusal and `JoltConfig.cs` 424 for `MaxBodies`). This test drives the
    // unset case. A range would let the capacity be wrong in either direction
    // and still pass, which is the one expectation in this test the owner
    // half does not already pin.
    let offset = recorded_seat_offset();
    let expected = i64::from(OVERSIZE_TABLE) + offset;
    assert!(
        expected > 0,
        "the capture's seat offset {offset} leaves no room in a {}-body table",
        OVERSIZE_TABLE
    );
    assert_eq!(
        expected as usize, placed,
        "the scene seated {placed} boxes in a {}-body table, while the \
         capture at its own recorded table size gives an offset of {offset}",
        OVERSIZE_TABLE
    );
    let counts = scene.scene_counts().expect("the scene counts");
    assert!(
        counts.bodies <= OVERSIZE_TABLE as usize,
        "the scene reports {} bodies past a {}-body table",
        counts.bodies,
        OVERSIZE_TABLE
    );
}

/// Every edge value decided the same way on both surfaces, one component at a
/// time, so a failure names the value and the field. This is the literal-table
/// half of the same contract the two fuzzes above drive with the generator.
#[test]
fn every_edge_value_is_decided_the_same_way_on_both_surfaces() {
    let _lock = refusal_lock();
    let placed_worker = worker(DESCRIPTOR_TABLE);
    let scene_worker = worker(DESCRIPTOR_TABLE);
    let reported_before = limit_hits("physics.body-finite");

    let mut checked = 0usize;
    let mut refusals = 0usize;
    for &bits in EDGE_BITS {
        for &(lane, index, is_half) in &LANES {
            let mut position = ADMISSIBLE_POSITION;
            let mut half = ADMISSIBLE_HALF;
            if is_half {
                half[index] = f32::from_bits(bits);
            } else {
                position[index] = f32::from_bits(bits);
            }
            let admissible = pin_verdict(position, half);
            let named = format!("0x{bits:08X} in {lane}");

            let before = limit_hits("physics.body-finite");
            let views_before = placed_worker.placed_views().expect("the views");
            let answer = placed_worker.create_placed(PlacedBody {
                flags: flags(),
                position,
                half,
            });
            let after = limit_hits("physics.body-finite");
            let views_after = placed_worker.placed_views().expect("the views");

            if admissible {
                assert_eq!(
                    before, after,
                    "the placed create reported {named}, which the pin admits"
                );
            } else {
                assert_eq!(
                    before + 1,
                    after,
                    "the placed create did not report {named}"
                );
                assert!(
                    !answer.expect("a refused create is still an answer").changed,
                    "the placed create stored {named}"
                );
                assert_eq!(
                    views_before.len(),
                    views_after.len(),
                    "the placed create took a native body for {named}"
                );
                refusals += 1;
            }

            // The same value on the scene's wood box.
            let scene_before = scene_worker.scene_counts().expect("the counts");
            let scene_answer = scene_worker.add_scene_box(half, position, true, 1.0);
            let scene_after = scene_worker.scene_counts().expect("the counts");
            if admissible {
                assert!(
                    !matches!(scene_answer, Err(NativeError::Bounds)),
                    "the scene refused {named} with the finite bound, which \
                     the pin admits"
                );
            } else {
                assert_eq!(
                    Err(NativeError::Bounds),
                    scene_answer,
                    "the scene did not refuse {named}"
                );
                assert_eq!(
                    scene_before.bodies, scene_after.bodies,
                    "the scene stored a body for {named}"
                );
            }
            checked += 1;
        }
    }

    assert_eq!(
        EDGE_BITS.len() * LANES.len(),
        checked,
        "every edge value was not decided on every lane"
    );
    assert!(
        refusals > 0,
        "no edge value was refused, so this test proved nothing"
    );
    assert!(
        limit_hits("physics.body-finite") - reported_before >= refusals as u64,
        "the bound reported fewer refusals than the edge table made"
    );
}

/// One physical part of the region scene, the shape the frame's restored prims
/// carry: a box whose half extents are `half`, at `position` and `rotation`,
/// dynamic, and its own linkset root. The size the scene refuses is twice
/// `half`, which `cook_inputs` derives from the shape as `JoltPrim.Size`
/// derives `_size`.
fn scene_prim(local: u32, position: [f32; 3], half: [f32; 3], rotation: [f32; 4]) -> ScenePrim {
    ScenePrim {
        local,
        shape: ScenePrimShape::Analytic(AnalyticShape::Box { half }),
        position,
        rotation,
        sensor: false,
        phantom: false,
        physical: true,
        convex: false,
        shape_none: false,
        dynamics: Some(PrimDynamics {
            density: 1000.0,
            gravity_modifier: 1.0,
            buoyancy: 0.0,
        }),
        link_root: local,
        friction: 0.6,
        restitution: 0.5,
    }
}

/// The pin's verdict on one part of the scene, on the size the two sides agree
/// on.
///
/// `NonFiniteGuard.OkSize` is applied to a prim's *size* (`JoltPrim.cs` 1146),
/// and a scene part carries half extents: `cook_inputs` doubles them into the
/// size, as `JoltPrim.Size` halves `_size` into them. Applying [`pin_verdict`]
/// to that derived size keeps the expectation the pin's rather than Ferroan's,
/// and it decides the one case where the two could differ — a half extent whose
/// double is not finite is a size the pin refuses too.
///
/// The orientation half is `NonFiniteGuard.Ok(Quaternion)`'s finiteness clause,
/// the four components finite (`NonFiniteGuard.cs` 48-50, applied at
/// `JoltPrim.cs` 1071). The same guard's `MinQuaternionLengthSq` clause is
/// deliberately not decided here: a finite quaternion under it is a degenerate
/// rotation rather than a non-finite input, `physics.prim-finite` does not claim
/// it and the LIMITS.md row says so, so a part carrying one is admissible to
/// this verdict and may go unseated without a report.
fn scene_verdict(position: [f32; 3], half: [f32; 3], rotation: [f32; 4]) -> bool {
    pin_verdict(position, [half[0] * 2.0, half[1] * 2.0, half[2] * 2.0])
        && scene_orientation(rotation)
}

/// The orientation half of [`scene_verdict`] on its own, so the loop below can
/// count the parts whose only non-finite input is their rotation.
fn scene_orientation(rotation: [f32; 4]) -> bool {
    rotation.iter().all(|value| value.is_finite())
}

/// The locals the tests below seat, distinct from the descriptor surfaces' and
/// from each other, so a failure names the path.
const SCENE_CONTROL_LOCAL: u32 = 7101;
const SCENE_FUZZ_LOCAL: u32 = 7102;
const SCENE_ORIENT_LOCAL: u32 = 7103;
const RECOOK_LOCAL: u32 = 7104;
const SETTER_LOCAL: u32 = 7201;

/// The region scene's own prim path, three ways in: `sync_scene_prims`, where
/// the frame's restored prims enter (`Physics::sync_scene_prims` ->
/// `RegionScene::sync_prims` -> `place_prim`); `recook_scene_prims`, where a
/// part the frame resized enters (`-> RegionScene::recook_prims` ->
/// `recook_prim`); and the wood box's gravity factor, the one field this rule
/// covers that a create descriptor does not carry.
///
/// All three refused a prim input the pin's `NonFiniteGuard` refuses and left no
/// readout under an id: `sync_prims` skips the prim on `place_prim(prim).is_ok()`
/// with no else branch and `recook_prims` does the same in its rebuild branch, so
/// the only trace there was the frame's aggregate "N of M prims are in the physics
/// scene" warning, which carries no id and cannot be told apart from a
/// `physics.scene-bodies` stop; `recook_prim`'s own refusal is noted as
/// `RecookRejected` and each setter's as a line naming the property and the
/// value's bits, and neither note carries an id. Pin9 logs every one of those refusals through
/// `NonFiniteGuard.Rejected`, naming the actor and the property (`JoltPrim.cs`
/// 1051 Position, 1071 Orientation, 1146 Size, 1441 GravModifier), so the
/// expectation is `physics.prim-finite` moving by one per refusal and the part
/// neither seated nor applied. Every generated part carries a position, a half
/// extent and an orientation, so all three of the guard's terms are under test;
/// the orientation also runs one component at a time over the three values that
/// are not numbers, which is what names the component in a failure.
#[test]
fn the_scene_path_reports_a_refused_prim_input() {
    let _lock = refusal_lock();
    let worker = worker(DESCRIPTOR_TABLE);

    // The positive control first: an admissible part is seated and draws no
    // report, so a boundary that refused everything could not pass. The counter
    // is process-global and the other tests in this binary raise it, so the
    // control compares against the count it started from, as they do.
    let control_before = limit_hits("physics.prim-finite");
    let control = worker
        .sync_scene_prims(
            Vec::new(),
            vec![scene_prim(
                SCENE_CONTROL_LOCAL,
                ADMISSIBLE_POSITION,
                ADMISSIBLE_HALF,
                ADMISSIBLE_ROTATION,
            )],
        )
        .expect("the scene answers");
    assert_eq!(1, control, "the admissible control seated nothing");
    assert_eq!(
        1,
        worker.scene_counts().expect("the counts").bodies,
        "the control took no body"
    );
    assert_eq!(
        control_before,
        limit_hits("physics.prim-finite"),
        "the admissible control drew a report from this bound"
    );

    let mut rng = Rng::new(0x0001_080B_D3F7);
    let mut refused = 0usize;
    let mut admitted = 0usize;
    let mut seated_parts = 0usize;
    let mut orientation_only = 0usize;
    for iteration in 0..DESCRIPTOR_ITERATIONS {
        let position = rng.vec3();
        let half = rng.vec3();
        let rotation = rng.vec4();
        // The case the rotation lane exists for: a part whose position and size
        // the pin admits and whose orientation it does not. Counted here so a
        // build that dropped the orientation term cannot hide behind the other
        // two lanes and still leave this loop green.
        if pin_verdict(position, [half[0] * 2.0, half[1] * 2.0, half[2] * 2.0])
            && !scene_orientation(rotation)
        {
            orientation_only += 1;
        }
        let admissible = scene_verdict(position, half, rotation);
        // One local every time, so the part replaces itself and the scene's
        // count cannot drift into the table's cap.
        let before = limit_hits("physics.prim-finite");
        let answer = catch_unwind(AssertUnwindSafe(|| {
            worker.sync_scene_prims(
                Vec::new(),
                vec![scene_prim(SCENE_FUZZ_LOCAL, position, half, rotation)],
            )
        }));
        let after = limit_hits("physics.prim-finite");
        let counts = worker.scene_counts().expect("the scene counts");
        assert!(
            counts.bodies <= DESCRIPTOR_TABLE as usize,
            "iteration {iteration}: the scene holds {} bodies past a {}-body table",
            counts.bodies,
            DESCRIPTOR_TABLE
        );
        // The count the sync seated, so the refusal branch below can assert the
        // part it expects was not. Both other arms panic, which is why this is
        // an expression and not a `mut` bound before the match.
        let seated_count = match answer {
            Ok(Ok(seated)) => {
                assert!(
                    seated <= 1,
                    "iteration {iteration}: one sync seated {seated} parts"
                );
                // A part the cook refuses is skipped too, and silently: that is
                // not this bound, so only a seated part has to be admissible.
                if seated == 1 {
                    assert!(
                        admissible,
                        "iteration {iteration}: the pin refuses position {position:?} half \
                         {half:?} rotation {rotation:?} and the scene seated it"
                    );
                    seated_parts += 1;
                }
                seated
            }
            Ok(Err(error)) => panic!(
                "iteration {iteration}: the scene sync answered {error:?} for position \
                 {position:?} half {half:?} rotation {rotation:?}, which is not a bound \
                 this path owns"
            ),
            Err(_) => panic!(
                "iteration {iteration}: the scene sync panicked for position {position:?} \
                 half {half:?} rotation {rotation:?}"
            ),
        };
        if admissible {
            assert_eq!(
                before, after,
                "iteration {iteration}: physics.prim-finite reported an admissible part \
                 (position {position:?} half {half:?} rotation {rotation:?})"
            );
            admitted += 1;
        } else {
            assert_eq!(
                0, seated_count,
                "iteration {iteration}: the pin refuses position {position:?} half {half:?} \
                 rotation {rotation:?} and the scene seated it"
            );
            assert_eq!(
                before + 1,
                after,
                "iteration {iteration}: the pin refuses position {position:?} half \
                 {half:?} rotation {rotation:?} and physics.prim-finite moved by {}",
                after.saturating_sub(before)
            );
            refused += 1;
        }
    }

    // The orientation, one component at a time, over the three values that are
    // not numbers. The loop above draws four components from the same table, so
    // this pass is what names the component and the value in a failure: a build
    // that dropped the orientation term of `place_prim`'s guard would seat a
    // part whose rotation is not a number, and the loop's verdict would say so
    // without naming which component caused it. Every case holds an admissible
    // position and half extent, so the rotation is the only thing that can
    // refuse.
    let mut orientation_refused = 0usize;
    for index in 0..4usize {
        for &value in &[f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut rotation = ADMISSIBLE_ROTATION;
            rotation[index] = value;
            let named = format!("rotation[{index}]={value:?}");
            let before = limit_hits("physics.prim-finite");
            let seated = worker
                .sync_scene_prims(
                    Vec::new(),
                    vec![scene_prim(
                        SCENE_ORIENT_LOCAL,
                        ADMISSIBLE_POSITION,
                        ADMISSIBLE_HALF,
                        rotation,
                    )],
                )
                .expect("the scene answers");
            assert_eq!(
                0, seated,
                "{named}: the scene seated a part whose orientation is not a number"
            );
            assert_eq!(
                before + 1,
                limit_hits("physics.prim-finite"),
                "{named} drew no report from physics.prim-finite"
            );
            orientation_refused += 1;
        }
    }
    // Two admissible orientations, so the pass above cannot be satisfied by a
    // boundary that refuses every orientation: the identity, and a half turn
    // about Z, exact in binary, which needs no renormalising on the way in.
    for &rotation in &[ADMISSIBLE_ROTATION, [0.0, 0.0, 1.0, 0.0]] {
        let before = limit_hits("physics.prim-finite");
        let seated = worker
            .sync_scene_prims(
                Vec::new(),
                vec![scene_prim(
                    SCENE_ORIENT_LOCAL,
                    ADMISSIBLE_POSITION,
                    ADMISSIBLE_HALF,
                    rotation,
                )],
            )
            .expect("the scene answers");
        assert_eq!(
            1, seated,
            "the admissible orientation {rotation:?} was not seated"
        );
        assert_eq!(
            before,
            limit_hits("physics.prim-finite"),
            "the admissible orientation {rotation:?} drew a report from this bound"
        );
    }

    // The re-cook path: `Physics::recook_scene_prims` ->
    // `RegionScene::recook_prims` -> `recook_prim`, which carries the same
    // three-part guard on the size, the position and the rotation
    // (`JoltPrim.cs` 1141-1168, the `Size` and `Shape` setters). The crate's own
    // test for this path asserts the applied count and the call-trace note; this
    // is the readout's, and the applied count is what the frame compares and
    // warns on. A refusal here leaves the part out of the count and answers
    // `Ok(0)` rather than an error, so the count is the assertion.
    let recook_before = limit_hits("physics.prim-finite");
    assert_eq!(
        1,
        worker
            .sync_scene_prims(
                Vec::new(),
                vec![scene_prim(
                    RECOOK_LOCAL,
                    ADMISSIBLE_POSITION,
                    ADMISSIBLE_HALF,
                    ADMISSIBLE_ROTATION,
                )],
            )
            .expect("the scene answers"),
        "the re-cook control part was not seated"
    );
    assert_eq!(
        recook_before,
        limit_hits("physics.prim-finite"),
        "seating the re-cook control drew a report from this bound"
    );
    let before = limit_hits("physics.prim-finite");
    let applied = worker
        .recook_scene_prims(vec![scene_prim(
            RECOOK_LOCAL,
            ADMISSIBLE_POSITION,
            ADMISSIBLE_HALF,
            ADMISSIBLE_ROTATION,
        )])
        .expect("the re-cook answers");
    assert_eq!(
        1, applied,
        "the admissible re-cook of a seated part was not applied"
    );
    assert_eq!(
        before,
        limit_hits("physics.prim-finite"),
        "an admissible re-cook drew a report from this bound"
    );
    let mut recook_refused = 0usize;
    for &value in &[f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let mut half = ADMISSIBLE_HALF;
        half[1] = value;
        let before = limit_hits("physics.prim-finite");
        let applied = worker
            .recook_scene_prims(vec![scene_prim(
                RECOOK_LOCAL,
                ADMISSIBLE_POSITION,
                half,
                ADMISSIBLE_ROTATION,
            )])
            .expect("the re-cook answers");
        assert_eq!(
            0, applied,
            "the re-cook applied a size that is not a number ({value:?})"
        );
        assert_eq!(
            before + 1,
            limit_hits("physics.prim-finite"),
            "the re-cook of a size {value:?} drew no report from physics.prim-finite"
        );
        recook_refused += 1;
    }

    // The gravity factor. Its rule is `NonFiniteGuard.Ok` on one float — finite,
    // so signed zero stays (`NonFiniteGuard.cs` 44) — at the `GravModifier`
    // setter (`JoltPrim.cs` 1441). Every case here holds an admissible half
    // extent and position, so the factor is the only thing that can refuse.
    let mut gravity_refused = 0usize;
    for &factor in &[f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let before = limit_hits("physics.prim-finite");
        let answer = worker.add_scene_box(ADMISSIBLE_HALF, ADMISSIBLE_POSITION, true, factor);
        assert_eq!(
            Err(NativeError::Bounds),
            answer,
            "the wood box took a gravity factor that is not a number ({factor:?})"
        );
        assert_eq!(
            before + 1,
            limit_hits("physics.prim-finite"),
            "the gravity factor {factor:?} drew no report from physics.prim-finite"
        );
        gravity_refused += 1;
    }
    for &factor in &[1.0f32, -0.0] {
        let before = limit_hits("physics.prim-finite");
        let answer = worker.add_scene_box(ADMISSIBLE_HALF, ADMISSIBLE_POSITION, true, factor);
        assert!(
            !matches!(answer, Err(NativeError::Bounds)),
            "the wood box refused a finite gravity factor ({factor:?}) with the finite bound"
        );
        assert_eq!(
            before,
            limit_hits("physics.prim-finite"),
            "a finite gravity factor ({factor:?}) drew a report from this bound"
        );
    }

    assert!(refused > 0, "the fuzz generated no part the pin refuses");
    assert!(admitted > 0, "the fuzz generated no admissible part");
    assert!(
        seated_parts > 0,
        "the fuzz seated no admissible part, so the path's own seating was only \
         proved by the control"
    );
    assert!(
        orientation_only > 0,
        "the fuzz generated no part whose only non-finite input was its rotation, \
         so the orientation term of the guard was never the thing under test"
    );
    assert_eq!(
        12, orientation_refused,
        "the orientation lanes were not all run"
    );
    assert_eq!(3, recook_refused, "the re-cook refusals were not all run");
    assert_eq!(
        3, gravity_refused,
        "the gravity-factor cases were not all run"
    );
    assert!(
        limit_hits("physics.prim-finite") - control_before
            >= refused as u64
                + orientation_refused as u64
                + recook_refused as u64
                + gravity_refused as u64,
        "the bound reported fewer refusals than this test made"
    );
}

/// One script-value setter's refusal of a value that is not a number: the call
/// answers and finds its part, the part's state is untouched, and
/// `physics.prim-finite` moved by exactly one.
fn refuses_and_reports(
    worker: &Physics,
    local: u32,
    named: &str,
    call: impl FnOnce() -> Result<usize, NativeError>,
) {
    let before = limit_hits("physics.prim-finite");
    let held = worker
        .scene_prim_state(local)
        .expect("the state call answers")
        .expect("the seated part");
    let found = call().expect("the setter call answers");
    assert_eq!(1, found, "the refused {named} did not find its part");
    assert_eq!(
        before + 1,
        limit_hits("physics.prim-finite"),
        "the non-finite {named} drew no report from physics.prim-finite"
    );
    let after = worker
        .scene_prim_state(local)
        .expect("the state call answers")
        .expect("the seated part");
    assert_eq!(held, after, "a refused {named} changed the part");
}

/// The five script-value setters, each on a value that is not a number.
///
/// Pin9 refuses those at the `JoltPrim` property setter and logs it through
/// `NonFiniteGuard.Rejected`, leaving the stored value (`JoltPrim.cs` 1297
/// Density, 1387 Friction, 1397 Restitution, 1441 GravModifier, 1599
/// RotationalVelocity). Ferroan refused them too, with a call-trace note and no
/// limit id, so a script that kept sending a NaN left no readout at all. The
/// expectation is one report per refusal and the part's state untouched.
#[test]
fn the_script_value_setters_report_a_refused_value() {
    let _lock = refusal_lock();
    let worker = worker(DESCRIPTOR_TABLE);
    // The counter is process-global and the other tests in this binary raise
    // it, so every claim below is a delta on the count this test started from.
    let seated_before = limit_hits("physics.prim-finite");
    let placed = worker
        .sync_scene_prims(
            Vec::new(),
            vec![scene_prim(
                SETTER_LOCAL,
                ADMISSIBLE_POSITION,
                ADMISSIBLE_HALF,
                ADMISSIBLE_ROTATION,
            )],
        )
        .expect("the scene answers");
    assert_eq!(1, placed, "the control part was not seated");
    assert_eq!(
        seated_before,
        limit_hits("physics.prim-finite"),
        "seating an admissible part drew a report from this bound"
    );

    for &value in &[f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let named = format!("{value:?}");
        refuses_and_reports(&worker, SETTER_LOCAL, &format!("friction {named}"), || {
            worker.set_scene_prim_friction(vec![(SETTER_LOCAL, value)])
        });
        refuses_and_reports(
            &worker,
            SETTER_LOCAL,
            &format!("restitution {named}"),
            || worker.set_scene_prim_restitution(vec![(SETTER_LOCAL, value)]),
        );
        refuses_and_reports(&worker, SETTER_LOCAL, &format!("density {named}"), || {
            worker.set_scene_prim_density(vec![(SETTER_LOCAL, value)])
        });
        refuses_and_reports(
            &worker,
            SETTER_LOCAL,
            &format!("gravity modifier {named}"),
            || worker.set_scene_prim_gravity_modifiers(vec![(SETTER_LOCAL, value)]),
        );
        // The spin's own answer tells the two cases apart: `true` for a number
        // the part takes and `false` for one it refuses.
        let before = limit_hits("physics.prim-finite");
        let held = worker
            .scene_prim_state(SETTER_LOCAL)
            .expect("the state call answers")
            .expect("the seated part");
        assert!(
            !worker
                .set_scene_prim_angular(SETTER_LOCAL, [value; 3])
                .expect("the spin call answers"),
            "a spin that is not a number ({named}) was taken"
        );
        assert_eq!(
            before + 1,
            limit_hits("physics.prim-finite"),
            "the non-finite spin {named} drew no report from physics.prim-finite"
        );
        let after = worker
            .scene_prim_state(SETTER_LOCAL)
            .expect("the state call answers")
            .expect("the seated part");
        assert_eq!(held, after, "a refused spin {named} changed the part");
    }

    // The positive control on the one setter whose answer distinguishes the
    // two cases: a finite spin is taken, and draws no report.
    let before = limit_hits("physics.prim-finite");
    assert!(
        worker
            .set_scene_prim_angular(SETTER_LOCAL, [0.0, 2.0, 0.0])
            .expect("the spin call answers"),
        "an admissible spin was refused"
    );
    assert_eq!(
        before,
        limit_hits("physics.prim-finite"),
        "an admissible spin drew a report from this bound"
    );
    // And one on a scalar setter: a finite density the part does not hold is
    // taken, and draws no report.
    admissible_draws_no_report("density 1500.0", || {
        worker.set_scene_prim_density(vec![(SETTER_LOCAL, 1500.0)])
    });
}

/// One admissible value: the call answers, finds its part, and draws no report
/// from `physics.prim-finite`. Without it a setter that refused every value,
/// reported or not, would pass the test above.
fn admissible_draws_no_report(named: &str, call: impl FnOnce() -> Result<usize, NativeError>) {
    let before = limit_hits("physics.prim-finite");
    let found = call().expect("the setter call answers");
    assert_eq!(1, found, "the admissible {named} did not find its part");
    assert_eq!(
        before,
        limit_hits("physics.prim-finite"),
        "the admissible {named} drew a report from physics.prim-finite"
    );
}

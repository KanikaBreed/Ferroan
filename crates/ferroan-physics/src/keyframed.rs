// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Replays `fixtures/jolt-record/keyframed.txt`, the P3.49 channel: a series of
//! plain position sets moves a fixed support as a kinematic body over the time
//! the heartbeat's steps cover, and a heartbeat that takes no step leaves the
//! waiting pose alone (`JoltScene.cs` 3107–3119, `JoltPrim.Kinematic.cs`
//! 360–434). A physical toggle inside a series is `JoltPrim.cs` 1168–1221
//! reaching `CreateBodyInternal` 531–657, which keeps the series.
//!
//! The comparison keeps every value the recording returns that this crate
//! exposes: the body's pose and velocity, its handle, the actor position, the
//! steps taken, the steps in all, the covered time and the simulated clock. The
//! recording also keeps the branch state of each heartbeat (`pending`, `moving`,
//! `seg`, `series`, `coasted`, `window`, `gap`); that state is C# private, and
//! the trace it explains is what is compared here. A glide, a followed pose, a
//! pose held `KinematicFollowBand` from the object, a jump, a turn past
//! `MoveJumpAngle` that lands on the running series, a waiting pose, a second
//! series that begins after the first ended on a fixed body, and a body made
//! dynamic and back inside one series each leave a different body position and
//! velocity behind.

use crate::{BodyEdit, BodyMotion, FlagBody, Physics, PlacedBody, StepView};
use ferroan_config::Config;

const TRACE: &str = include_str!("../../../fixtures/jolt-record/keyframed.txt");

/// One recorded run: the sets a script makes, the time apart, whether a
/// heartbeat that takes no step is injected into it, and a turn past
/// `MoveJumpAngle` that lands on the running series right after the set at
/// this index. `rest` is the quiet time after the first burst of sets, and
/// `steps2` the second burst it lets in: the first series has ended on a
/// fixed body by then, and the burst begins another one. `physical` is the
/// pair of times at which the prim is made physical and non-physical again,
/// each landing in the heartbeat whose window it enters as the sets do.
struct Run {
    name: &'static str,
    interval: f64,
    steps: &'static [f32],
    rest: f64,
    steps2: &'static [f32],
    zero: bool,
    turn: Option<(usize, [f32; 4])>,
    physical: Option<(f64, f64)>,
}

const RUNS: [Run; 8] = [
    // llSetPos costs 0.2 s a call, so the mean gap is over KinematicTrackGapBeats
    // heartbeats and the body glides to each pose over it.
    Run {
        name: "glide",
        interval: 0.2,
        steps: &[0.25, 0.25, 0.25, 0.25],
        rest: 0.0,
        steps2: &[],
        zero: false,
        turn: None,
        physical: None,
    },
    // Core's motion timer sets a pose every 50 ms, so the mean gap stays at the
    // heartbeat and the body is followed at the mean of the last speeds.
    Run {
        name: "track",
        interval: 0.05,
        steps: &[0.05, 0.05, 0.05, 0.05, 0.05, 0.05, 0.05, 0.05, 0.05, 0.05],
        rest: 0.0,
        steps2: &[],
        zero: false,
        turn: None,
        physical: None,
    },
    // The same timer with sets of unequal length: the mean of the last speeds
    // under-reads the long one, so the body falls behind and FOLLOW_BAND holds
    // it that far from the pose instead of letting it trail.
    Run {
        name: "band",
        interval: 0.05,
        steps: &[0.05, 0.05, 0.05, 0.05, 0.05, 0.05, 0.5, 0.05, 0.05, 0.05],
        rest: 0.0,
        steps2: &[],
        zero: false,
        turn: None,
        physical: None,
    },
    // The last set is across the platform, not a motion: the body is put there
    // with no velocity.
    Run {
        name: "jump",
        interval: 0.2,
        steps: &[0.25, 0.25, 0.25, 6.0],
        rest: 0.0,
        steps2: &[],
        zero: false,
        turn: None,
        physical: None,
    },
    // A half turn about Z, exactly representable and past MoveJumpAngle, lands
    // on the running series after its eighth set: the body is put at the pose
    // with the new orientation and no velocity, the speeds are forgotten, and
    // the series goes on turned. The ninth set is ten times the others, so the
    // tracking that resumes shows the forgetting: a mean that still held the
    // pre-turn speeds would move the body somewhere else.
    Run {
        name: "turn",
        interval: 0.05,
        steps: &[0.05, 0.05, 0.05, 0.05, 0.05, 0.05, 0.05, 0.05, 0.5, 0.05],
        rest: 0.0,
        steps2: &[],
        zero: false,
        turn: Some((7, [0.0, 0.0, 1.0, 0.0])),
        physical: None,
    },
    // The glide series with one heartbeat that takes no step, injected on the
    // heartbeat that began the series while its first pose is still waiting.
    Run {
        name: "zero",
        interval: 0.2,
        steps: &[0.25, 0.25, 0.25, 0.25],
        rest: 0.0,
        steps2: &[],
        zero: true,
        turn: None,
        physical: None,
    },
    // The quiet time ends the first series on a fixed body, and a second burst
    // of sets 0.8 s after the last one begins another: its first set is only a
    // reposition, its gap being past the quiet time, its second begins the new
    // series on a body of its own, and that series ends on a fixed body too. A
    // move state that outlived the first series would leave every beat after
    // the end fixed where the recording moves.
    Run {
        name: "restart",
        interval: 0.2,
        steps: &[0.25, 0.25, 0.25, 0.25],
        rest: 0.8,
        steps2: &[0.3, 0.3, 0.3, 0.3],
        zero: false,
        turn: None,
        physical: None,
    },
    // The same series with the prim made physical for two heartbeats and
    // non-physical again, and one set after it. The body is dynamic across the
    // window with the series kept, made where the object is and with the velocity
    // the actor carries — none here, because no drain ever wrote one for a prim
    // that has never been physical — so it holds the pose's x and falls in z.
    // Toggled back it is kinematic on a body of its own, at rest, where the fall
    // left it 0.16 m under the pose, and the next set is only a pose it glides to:
    // up to the pose's z as well as along x. A port that drops the series
    // across the toggle leaves this body kinematic with no move to follow: it never
    // ends and the set only moves it.
    Run {
        name: "physical",
        interval: 0.2,
        steps: &[0.25, 0.25, 0.25, 0.25],
        rest: 0.25,
        steps2: &[0.25],
        zero: false,
        turn: None,
        physical: Some((0.68, 0.85)),
    },
];

/// What this crate has reached at one beat: the steps the last heartbeat took,
/// the steps in all, and the simulated clock those covered times add up to.
#[derive(Clone, Copy)]
struct Reached {
    count: i32,
    total: i64,
    clock: f64,
}

const START: Reached = Reached {
    count: 0,
    total: 0,
    clock: 0.0,
};

/// What this crate has reached after one heartbeat. A heartbeat that took no
/// step adds nothing to the clock, as `SimulateSubsteps` returns before
/// `StepKinematics` (`JoltScene.cs` 3113–3119).
fn after(count: i32, total: i64, reached: Reached, step_seconds: f32) -> Reached {
    Reached {
        count,
        total,
        clock: reached.clock
            + if count > 0 {
                f64::from(step_seconds * count as f32)
            } else {
                0.0
            },
    }
}

/// One run's recorded beats, read in file order.
struct Lines<'a> {
    all: &'a [&'static str],
    at: usize,
    run: &'static str,
}

impl Lines<'_> {
    fn take(&mut self) -> &'static str {
        let line = *self
            .all
            .get(self.at)
            .unwrap_or_else(|| panic!("{} runs out of beats", self.run));
        self.at += 1;
        line
    }

    fn left(&self) -> usize {
        self.all.len() - self.at
    }
}

fn header(name: &str) -> &str {
    TRACE
        .lines()
        .take_while(|line| !line.is_empty())
        .find_map(|line| line.strip_prefix(&format!("{name} ")))
        .unwrap_or_else(|| panic!("keyframed.txt has no {name}"))
}

fn header_bits(name: &str) -> u32 {
    u32::from_str_radix(header(name), 16).unwrap()
}

fn beats(run: &str) -> Vec<&'static str> {
    let prefix = format!("{run} beat ");
    TRACE
        .lines()
        .filter(move |line| line.starts_with(&prefix))
        .collect()
}

fn field<'a>(line: &'a str, name: &str) -> &'a str {
    let mut fields = line.split_ascii_whitespace();
    fields.find(|&token| token == name).unwrap();
    fields.next().unwrap()
}

fn bits(line: &str, name: &str) -> u32 {
    u32::from_str_radix(field(line, name), 16).unwrap()
}

fn floats<const N: usize>(line: &str, keys: [&str; N]) -> [f32; N] {
    keys.map(|key| f32::from_bits(bits(line, key)))
}

/// One beat of one run, against the body this crate left. Returns this crate's
/// handle and the recorded one, so the next beat can compare their changes.
///
/// The two handles are not the same number: Ferroan's Jolt binding packs the
/// pool index and the generation at different bits and gives the first body
/// index 0, where the C# module's first recorded prim is index 1 (Q156, and
/// `live_flags.rs`, which compares the parts). What the recording returns and
/// this crate must reproduce is *when* the body is replaced, so the change is
/// what is compared here.
fn check(
    worker: &Physics,
    line: &'static str,
    reached: Reached,
    step_seconds: f32,
    previous: Option<(u32, u32)>,
) -> (u32, u32) {
    let view = worker.placed_views().unwrap()[0];
    assert_eq!(
        view.motion == BodyMotion::Kinematic,
        field(line, "kinematic") == "1",
        "{line}"
    );
    let recorded: u32 = field(line, "handle").parse().unwrap();
    if let Some((was, recorded_was)) = previous {
        assert_eq!(view.id != was, recorded != recorded_was, "{line} handle");
    }
    assert_eq!(
        view.position,
        floats(line, ["px", "py", "pz"]),
        "{line} body"
    );
    assert_eq!(
        view.rotation,
        floats(line, ["qx", "qy", "qz", "qw"]),
        "{line} body rotation"
    );
    assert_eq!(
        view.velocity,
        floats(line, ["vx", "vy", "vz"]),
        "{line} body velocity"
    );
    assert_eq!(
        view.actor_position,
        floats(line, ["ax", "ay", "az"]),
        "{line} actor"
    );
    assert_eq!(
        reached.count,
        field(line, "n").parse::<i32>().unwrap(),
        "{line} steps taken"
    );
    assert_eq!(
        reached.total,
        field(line, "steps").parse::<i64>().unwrap(),
        "{line} steps in all"
    );
    // The covered time is what the heartbeat's steps cover, and the clock is
    // what those covered times add up to (JoltScene.cs 264).
    assert_eq!(
        (step_seconds * reached.count as f32).to_bits(),
        bits(line, "covered"),
        "{line} covered"
    );
    assert_eq!(
        reached.clock.to_bits(),
        u64::from_str_radix(field(line, "clock"), 16).unwrap(),
        "{line} clock"
    );
    (view.id, recorded)
}

/// The platform of every run: a lone non-physical 4×4×1 box over flat field.
fn platform() -> Physics {
    placed(false)
}

/// The same platform, created with `kinematic` already set.
fn placed(kinematic: bool) -> Physics {
    let rate: f64 = header("rate_hz").parse().unwrap();
    let config = Config::parse(&format!(
        "[Startup]\nphysics = Jolt\n[Jolt]\nPhysicsStepRate = {}\nMovedPrimsCarryRiders = true\n",
        header("physics_rate_hz")
    ))
    .unwrap();
    let worker = Physics::start(&config, (1.0 / rate) as f32).unwrap();
    worker
        .create_placed(PlacedBody {
            flags: FlagBody {
                physical: false,
                phantom: false,
                volume_detect: false,
                selected: false,
                kinematic,
            },
            position: [128.0, 128.0, f32::from_bits(header_bits("platform_pz"))],
            half: [2.0, 2.0, 0.5],
        })
        .unwrap();
    worker
}

/// Replays one recorded run through the real path: a placed body, position sets
/// — and, where the run turns, the orientation — on the edit channel and
/// heartbeats on the frame channel.
fn replay(run: Run) {
    let rate: f64 = header("rate_hz").parse().unwrap();
    let dt = 1.0 / rate;
    let step_seconds = f32::from_bits(header_bits("step_seconds"));
    let worker = platform();
    let lines = beats(run.name);
    let mut lines = Lines {
        all: &lines,
        at: 0,
        run: run.name,
    };

    // The harness runs a whole number of heartbeats over the run's duration and
    // writes a beat before each one's sets and step, one after the region loads,
    // and one more for the zero-step run's injected heartbeat. The duration adds
    // up the two bursts of sets, the quiet time between them and the tail, in
    // the same order the recorder does and rounded to f32 as it rounds it.
    let duration =
        ((run.steps.len() + run.steps2.len()) as f64 * run.interval + run.rest + 1.0) as f32 as f64;
    let frames = (duration / dt - 1e-9).ceil() as usize;
    assert_eq!(lines.left(), frames + 1 + usize::from(run.zero));
    let mut handles = check(&worker, lines.take(), START, step_seconds, None);

    let mut actor = [128.0f32, 128.0, f32::from_bits(header_bits("platform_pz"))];
    let mut next_set = 0.0f64;
    let mut made = 0usize;
    let mut reached = START;
    let mut injected = false;
    let mut rested = false;
    let mut physical = false;
    let mut released = false;
    for k in 0..frames {
        handles = check(&worker, lines.take(), reached, step_seconds, Some(handles));
        // Inputs land half a heartbeat before the step, and a set falls in the
        // heartbeat whose window it enters (Harness.cs 1910–1918).
        let until = k as f64 * dt + dt;
        while next_set < until - 1e-9 && made < run.steps.len() {
            actor[0] += run.steps[made];
            assert!(
                worker
                    .edit_body(0, BodyEdit::Position(actor))
                    .unwrap()
                    .applied,
                "{} set {made}",
                run.name
            );
            if let Some((_, turn)) = run.turn.filter(|(at, _)| *at == made) {
                assert!(
                    worker
                        .edit_body(0, BodyEdit::Rotation(turn))
                        .unwrap()
                        .applied,
                    "{} turn",
                    run.name
                );
            }
            next_set += run.interval;
            made += 1;
        }
        if made >= run.steps.len() && !run.steps2.is_empty() {
            // The quiet time of the second burst is inserted once, when the
            // first burst is spent, so its sets are scheduled from there on.
            if !rested {
                rested = true;
                next_set += run.rest;
            }
            while next_set < until - 1e-9 && made < run.steps.len() + run.steps2.len() {
                actor[0] += run.steps2[made - run.steps.len()];
                assert!(
                    worker
                        .edit_body(0, BodyEdit::Position(actor))
                        .unwrap()
                        .applied,
                    "{} set {made}",
                    run.name
                );
                next_set += run.interval;
                made += 1;
            }
        }
        if let Some((on, off)) = run.physical {
            // The toggle lands in the heartbeat whose window the time enters, as the
            // sets do, and before that heartbeat's step (Harness.cs 1910–1918).
            if !physical && on < until - 1e-9 {
                assert!(
                    worker
                        .edit_body(0, BodyEdit::Physical(true))
                        .unwrap()
                        .applied,
                    "{} physical on",
                    run.name
                );
                physical = true;
            }
            if physical && !released && off < until - 1e-9 {
                assert!(
                    worker
                        .edit_body(0, BodyEdit::Physical(false))
                        .unwrap()
                        .applied,
                    "{} physical off",
                    run.name
                );
                released = true;
            }
        }
        if run.zero && !injected && waiting(&worker) {
            // The series has begun and its first pose is waiting. This heartbeat
            // takes no step, so SimulateSubsteps returns before StepKinematics
            // and the pose stays where it was.
            let step = worker.heartbeat(f64::from(0.00001f32)).unwrap();
            assert_eq!(step.count, 0, "{} injected heartbeat", run.name);
            reached = after(step.count, step.total_steps, reached, step_seconds);
            handles = check(&worker, lines.take(), reached, step_seconds, Some(handles));
            injected = true;
        }
        let step = worker.heartbeat(dt).unwrap();
        reached = after(step.count, step.total_steps, reached, step_seconds);
    }
    assert_eq!(
        made,
        run.steps.len() + run.steps2.len(),
        "{} sets",
        run.name
    );
    assert!(!run.zero || injected, "{} never took a step", run.name);
    if run.physical.is_some() {
        assert!(physical && released, "{} never toggled", run.name);
    }
    assert_eq!(lines.left(), 0, "{} has beats left over", run.name);
}

/// The body is kinematic and a pose waits for it, as `NoteMoveSet` left it.
fn waiting(worker: &Physics) -> bool {
    worker.placed_views().unwrap()[0].motion == BodyMotion::Kinematic
}

#[test]
fn a_series_of_plain_sets_moves_the_support_over_the_covered_time() {
    for run in RUNS {
        replay(run);
    }
}

#[test]
fn a_heartbeat_that_takes_no_step_leaves_the_waiting_pose_alone() {
    // The glide series, up to the heartbeat that begins it: the first set falls
    // while the region is still loading and only repositions the body, the second
    // stamps the clock, and the third is the second set of a series.
    let worker = platform();
    let mut actor = [128.0f32, 128.0, f32::from_bits(header_bits("platform_pz"))];
    for k in 0..4 {
        if k % 2 == 0 {
            actor[0] += 0.25;
            assert!(
                worker
                    .edit_body(0, BodyEdit::Position(actor))
                    .unwrap()
                    .applied
            );
        }
        worker.heartbeat(1.0 / 11.0).unwrap();
    }
    actor[0] += 0.25;
    assert!(
        worker
            .edit_body(0, BodyEdit::Position(actor))
            .unwrap()
            .applied
    );
    let waiting = worker.placed_views().unwrap()[0];
    assert_eq!(waiting.motion, BodyMotion::Kinematic);
    assert_eq!(waiting.actor_position, actor);

    // A heartbeat whose accumulator takes no step: the body, its handle and the
    // actor position are all left alone, and the waiting pose is still waiting.
    let quiet = worker.heartbeat(f64::from(0.00001f32)).unwrap();
    assert_eq!(quiet.count, 0);
    let after = worker.placed_views().unwrap()[0];
    assert_eq!(after.position, waiting.position);
    assert_eq!(after.rotation, waiting.rotation);
    assert_eq!(after.id, waiting.id);
    assert_eq!(after.actor_position, waiting.actor_position);

    // The next heartbeat carries the waiting pose out over the time it covers.
    let taken = worker.heartbeat(1.0 / 11.0).unwrap();
    assert!(taken.count > 0);
    let moved: StepView = worker.placed_views().unwrap()[0];
    assert_eq!(moved.id, waiting.id);
    assert_ne!(moved.position, waiting.position);
    assert!(moved.position[0] > waiting.position[0]);
    assert!(moved.position[0] < actor[0], "the body trails the object");
}

#[test]
fn a_body_created_kinematic_is_repositioned_and_starts_no_move() {
    // `JoltPrim.cs` 1059 tests the body's kinematic state before it looks for a
    // series, and the port keeps the state and the stored move together: a body
    // created with `kinematic` is created `MovingStatic`, not `Static`, and the
    // only two places that set the flag true both leave a move to follow with it
    // — `note_move_set` records the move and recreates the body under
    // `MovingStatic` at the same time, and `set_physical` keeps the stored move
    // across the recreate. `end_move` is the only place that clears the flag, and
    // it clears the move with it. So a set on a body that was already kinematic
    // and has no move to follow only repositions it: the handle does not change,
    // and no heartbeat moves it towards anything.
    let worker = placed(true);
    for _ in 0..3 {
        worker.heartbeat(1.0 / 11.0).unwrap();
    }
    let before: StepView = worker.placed_views().unwrap()[0];
    assert_eq!(before.motion, BodyMotion::Kinematic);
    let target = [
        before.position[0] + 0.25,
        before.position[1],
        before.position[2],
    ];
    assert!(
        worker
            .edit_body(0, BodyEdit::Position(target))
            .unwrap()
            .applied,
        "the set was refused"
    );
    let after: StepView = worker.placed_views().unwrap()[0];
    assert_eq!(
        after.id, before.id,
        "a move began on a body that was already kinematic"
    );
    assert_eq!(
        after.position, target,
        "the set did not reposition the body"
    );
    assert_eq!(after.actor_position, target, "the actor target moved");
    worker.heartbeat(1.0 / 11.0).unwrap();
    let stepped: StepView = worker.placed_views().unwrap()[0];
    assert_eq!(
        stepped.position, target,
        "a heartbeat moved a body with no move to follow"
    );
}

#[test]
fn a_set_inside_the_dynamic_window_repositions_the_body_and_begins_no_series() {
    // `JoltPrim.cs` 1059–1061 sends a set on a prim whose body is not kinematic to
    // `WatchesMoves && NoteMoveSet`, and `WatchesMoves`
    // (`JoltPrim.Kinematic.cs` 225) is false for a physical prim, so the set falls
    // through to `RepositionBody()` (1100–1124), which sets the body's transform at
    // once. A series kept across the toggle must not turn that set into a waiting
    // pose on a body no heartbeat steps, and must not begin a second series; the
    // recording does not reach this branch, because no run sets a prim inside the
    // window (`docs/found/Q130.md`).
    let worker = platform();
    let mut actor = [128.0f32, 128.0, f32::from_bits(header_bits("platform_pz"))];
    for _ in 0..6 {
        actor[0] += 0.25;
        assert!(
            worker
                .edit_body(0, BodyEdit::Position(actor))
                .unwrap()
                .applied,
            "the set was refused"
        );
        worker.heartbeat(1.0 / 11.0).unwrap();
        if waiting(&worker) {
            break;
        }
    }
    assert!(waiting(&worker), "no series began");

    // Physical: the body is recreated dynamic and the series is kept with it.
    assert!(
        worker
            .edit_body(0, BodyEdit::Physical(true))
            .unwrap()
            .applied,
        "the toggle was refused"
    );
    let turned: StepView = worker.placed_views().unwrap()[0];
    assert_eq!(turned.motion, BodyMotion::Dynamic);
    worker.heartbeat(1.0 / 11.0).unwrap();
    let falling: StepView = worker.placed_views().unwrap()[0];

    // The set inside the window: moved to the pose at once, on the same handle.
    let target = [
        falling.position[0] + 0.25,
        falling.position[1],
        falling.position[2],
    ];
    assert!(
        worker
            .edit_body(0, BodyEdit::Position(target))
            .unwrap()
            .applied,
        "the set was refused"
    );
    let posed: StepView = worker.placed_views().unwrap()[0];
    assert_eq!(
        posed.id, falling.id,
        "a set inside the window remade the body"
    );
    assert_eq!(
        posed.position, target,
        "the set was not repositioned at once"
    );
    assert_eq!(
        posed.actor_position, target,
        "the actor did not take the pose"
    );

    // Toggled back, the series is still there: a kinematic body of its own.
    assert!(
        worker
            .edit_body(0, BodyEdit::Physical(false))
            .unwrap()
            .applied,
        "the toggle back was refused"
    );
    let back: StepView = worker.placed_views().unwrap()[0];
    assert_eq!(
        back.motion,
        BodyMotion::Kinematic,
        "the series did not survive the toggle"
    );
    assert_ne!(back.id, posed.id, "the toggle back did not remake the body");
}

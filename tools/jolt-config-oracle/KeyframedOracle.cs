// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// P3.49 (Q130): the covered time and the heartbeat that takes no steps.
//
// JoltScene.SimulateSubsteps (3107-3119) takes n = _substeps.Advance(timeStep) steps, returns 1f
// before StepKinematics when n is 0, and otherwise calls StepKinematics(n * dt): the time the steps
// of this heartbeat cover. JoltPrim.StepKinematic (360-434) spends that time. A move further than
// max(KinematicJumpDistance, KinematicJumpSpeed * seconds) puts the body at the pose with no
// velocity. A series of plain sets whose mean gap is over KinematicTrackGapBeats heartbeats glides
// to each pose over the gap (StepMoveSegment, 289-299). One that comes about every heartbeat is
// followed at the mean of the last KinematicSpeedWindow speeds (MeanSpeed, 308-314) and kept within
// KinematicFollowBand of the pose (StepTracked, 319-332). A heartbeat with no new pose coasts once
// at the speed it had (CoastTracked, 336-348) and then stops at the last pose.
//
// The repeated position set shares that mechanism. The second set of a series makes the body
// kinematic at the pose it had and leaves the set as a target (JoltPrim.Kinematic.cs 191-258,
// JoltPrim.cs 1046-1082); every set after it is only a pose, and the scene clock that judges the
// gaps advances by the covered time of each heartbeat that steps (JoltScene.cs 260-273). Nothing
// rests on the platform here: support and riders are P3.75.
//
// Eight runs are recorded, each read twice: plain sets 0.2 s apart, which glide to each pose over
// the gap; plain sets 0.05 s apart, which are followed at the mean speed; the same with one set
// ten times the others, which the follow band holds; a series that ends in a jump; a half turn
// about Z, past MoveJumpAngle, that lands on the running series and puts the body at the pose
// with the new orientation and no velocity; a series with a heartbeat that takes no step injected
// while a pose waits; a second burst of sets after the quiet time has ended the first series
// on a fixed body, which begins another one; and a physical toggle inside a running series, which
// makes the body dynamic and back kinematic on one of its own. Every beat line carries the
// private state the branch decision reads, so a port that takes the other branch cannot produce it.
//
// The toggle run is the pin for JoltPrim.IsPhysical (1168-1187) and RecreateBody (1196-1221)
// reaching CreateBodyInternal (531-657) mid-series: that recomputes _kinematicBody from
// KinematicWanted (JoltPrim.Kinematic.cs 137-139) and resets the waiting pose, the glide and the
// moved flag (560-567), while _moveKinematic, its gap and its speed window survive, their writers
// being the hint setter, NoteMoveSet and EndMove (112, 250, 254, 354). So the body is made where
// the object is (571), with the velocity the actor carries (573-574): none here, because no drain
// ever wrote one for a prim that has never been physical, ApplyStepState returning at once for a
// kinematic body (682-683) and a static one never being active. The dynamic body therefore holds
// the pose's x and falls in z. Toggled back, 604-612 makes a kinematic body at rest where the fall
// left it, and the series goes on: the next set is only a pose, and the body glides to it from
// there.
//
// The first set of a run lands while the region is still loading, when JoltPrim.WatchesMoves is off
// and the set only repositions the body, so a series needs three sets before its second one begins
// it. That is recorded, not worked around.

using System.Globalization;
using System.Reflection;
using System.Text;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Region.PhysicsModules.Jolt;
using OpenSim.Region.PhysicsModules.Jolt.Harness;
using OpenSim.Region.PhysicsModules.SharedBase;

namespace Ferroan.JoltConfigOracle;

static partial class RecordOracle
{
    const float KeyPlatformZ = 25f;
    const float KeyField = 0f;
    const double KeyPhysicsRate = 45.0;
    const double KeyRate = 11.0;
    const float KeyTail = 1.0f;

    static string KeyframedText()
    {
        string first = CaptureKeyframed();
        string second = CaptureKeyframed();
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("keyframed recording differed between two reads");
        return first;
    }

    static string CaptureKeyframed()
    {
        KeyRun seen = null;
        var lines = new List<string>();
        foreach (KeySeriesRun run in KeyRuns())
        {
            KeyRun recorded = KeySeries(run);
            if (seen == null)
                seen = recorded;
            lines.AddRange(recorded.Lines);
        }

        var text = new StringBuilder();
        text.Append(FormatLine).Append('\n');
        text.Append("channel harness\n");
        text.Append("scenario keyframed\n");
        text.Append("baseline ").Append(Baseline).Append('\n');
        text.Append("source_scene JoltScene.cs 3107-3119\n");
        text.Append("source_step JoltPrim.Kinematic.cs 360-434\n");
        text.Append("source_set JoltPrim.cs 1046-1082\n");
        text.Append("source_series JoltPrim.Kinematic.cs 191-258\n");
        text.Append("source_clock JoltScene.cs 260-273\n");
        text.Append("source_toggle JoltPrim.cs 1168-1221\n");
        text.Append("source_create JoltPrim.cs 531-657\n");
        text.Append("carriers 0\n");
        text.Append("rate_hz 11\n");
        text.Append("physics_rate_hz 45\n");
        text.Append("reads 2\n");
        text.Append("heartbeat ").Append(F(1f / 11f)).Append('\n');
        text.Append("gravity_z ").Append(F(seen.Gravity)).Append('\n');
        text.Append("linear_damping ").Append(F(seen.Damping)).Append('\n');
        text.Append("collision_steps ").Append(seen.CollisionSteps.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("field_z ").Append(F(KeyField)).Append('\n');
        text.Append("platform_pz ").Append(F(KeyPlatformZ)).Append('\n');
        text.Append(KeyConstants(seen));
        text.Append('\n');
        foreach (string line in lines)
            text.Append(line).Append('\n');
        return text.ToString();
    }

    // TurnAt is the index of the set after which the turn lands on the running series; -1 is no
    // turn. Rest is the quiet time between the first burst of sets and Steps2, the second burst:
    // longer than MoveQuietSeconds, so the first series has ended on a fixed body before it.
    // PhysicalOn and PhysicalOff are the times at which the prim is made physical and non-physical
    // again, in the heartbeat whose window the time enters as the sets are; NaN is no toggle.
    private readonly record struct KeySeriesRun(
        string Name, double Interval, float[] Steps, bool ZeroStep,
        int TurnAt = -1, Quaternion Turn = default,
        double Rest = 0.0, float[] Steps2 = null,
        double PhysicalOn = double.NaN, double PhysicalOff = double.NaN);

    private static KeySeriesRun[] KeyRuns() => new[]
    {
        // llSetPos costs 0.2 s a call, so a script that steps a platform with it leaves about
        // MoveMaxGapSeconds between sets: the mean gap is over KinematicTrackGapBeats heartbeats and
        // the body glides to each pose over the gap.
        new KeySeriesRun("glide", 0.2, new[] { 0.25f, 0.25f, 0.25f, 0.25f }, false),
        // Core's motion timer sets a pose every 50 ms, so a heartbeat holds the poses of a little
        // more than the time its steps cover: the mean gap stays at the heartbeat and the body is
        // followed at the mean of the last KinematicSpeedWindow speeds.
        new KeySeriesRun(
            "track", 0.05,
            new[] { 0.05f, 0.05f, 0.05f, 0.05f, 0.05f, 0.05f, 0.05f, 0.05f, 0.05f, 0.05f }, false),
        // Sets of unequal length, the long one landing after the series has begun and the body is
        // already following. The mean of the last KinematicSpeedWindow speeds under-reads it, so the
        // body falls further behind than KinematicFollowBand allows and the band pulls it back to
        // that distance from the pose. Equal sets land on the pose exactly and never reach it.
        new KeySeriesRun(
            "band", 0.05,
            new[] { 0.05f, 0.05f, 0.05f, 0.05f, 0.05f, 0.05f, 0.5f, 0.05f, 0.05f, 0.05f }, false),
        // The last set is across the platform, not a motion: the body is put there with no velocity.
        new KeySeriesRun("jump", 0.2, new[] { 0.25f, 0.25f, 0.25f, 6f }, false),
        // A half turn about Z, exactly representable so both sides hand Jolt the same bits, lands
        // on the running series right after its eighth set: the body is put at the pose with the
        // new orientation and no velocity, and the speeds are forgotten. The ninth set is ten times
        // the others, so the tracking that resumes shows the forgetting: a mean that still held the
        // pre-turn speeds would move the body somewhere else. The series goes on after the turn.
        new KeySeriesRun(
            "turn", 0.05,
            new[] { 0.05f, 0.05f, 0.05f, 0.05f, 0.05f, 0.05f, 0.05f, 0.05f, 0.5f, 0.05f },
            false, 7, new Quaternion(0f, 0f, 1f, 0f)),
        // A series with one heartbeat that takes no step, injected on the heartbeat whose sets began
        // the series, while its first pose is still waiting.
        new KeySeriesRun("zero", 0.2, new[] { 0.25f, 0.25f, 0.25f, 0.25f }, true),
        // The quiet time ends the first series on a fixed body (EndMove clears _moveKinematic and
        // SyncKinematicBody makes the body static again), and a second burst of sets arrives 0.8 s
        // after the last one: its first set is only a reposition, its gap being past the quiet
        // time, its second begins a new series on a body of its own, and that series ends on a
        // fixed body too. A move state that outlived the first series would leave every beat after
        // the end fixed where this run moves.
        new KeySeriesRun(
            "restart", 0.2,
            new[] { 0.25f, 0.25f, 0.25f, 0.25f }, false, -1, default,
            0.8, new[] { 0.3f, 0.3f, 0.3f, 0.3f }),
        // A physical toggle inside the running series, and a set after it. 0.68 s
        // enters the window of heartbeat 7 and 0.85 s of heartbeat 9, so heartbeats 7
        // and 8 step a dynamic body. IsPhysical recreates the body
        // (JoltPrim.cs 1168-1221), which reads KinematicWanted
        // (JoltPrim.Kinematic.cs 137-139) and keeps _moveKinematic, so the body is a
        // dynamic one while the prim is physical, made where the object is with the
        // velocity the actor carries, which is none here because no drain ever wrote
        // one for a prim that has never been physical, and kinematic again on a body
        // of its own when the prim is not, at rest and where the fall left it. The
        // next set is only a pose, and the body glides to it from there. A port that
        // drops the series across the toggle leaves the body kinematic with no move
        // to follow: it never ends, and the set only moves it.
        new KeySeriesRun(
            "physical", 0.2,
            new[] { 0.25f, 0.25f, 0.25f, 0.25f }, false, -1, default,
            0.25, new[] { 0.25f },
            0.68, 0.85),
    };

    // One recording run. A beat is written before the heartbeat's sets and its step, so the beat
    // after a set describes the step that set drove: n is the steps that heartbeat took, and steps
    // and clock are cumulative. The clock is the sum of the covered times, which is what a heartbeat
    // that takes no step leaves alone.
    private sealed class KeyRun
    {
        public string Name;
        public int TurnAt = -1;
        public Quaternion Turn;
        public JoltScene Scene;
        public PhysicsActor Platform;
        public float Gravity = float.NaN;
        public float Damping = float.NaN;
        public int CollisionSteps = -1;
        public float StepSeconds = float.NaN;
        public int ZeroBeat = -1;
        public bool Physical;
        public readonly List<string> Lines = new();
        long lastSteps = -1;
        int beat;

        public void Remember()
        {
            if (!float.IsNaN(StepSeconds))
                return;
            Gravity = Component(Member(Scene, "DefaultGravity"), "Z");
            Damping = (float)Member(Scene, "PrimLinearDamping");
            CollisionSteps = (int)Member(Scene, "CollisionSteps");
            object substeps = Member(Scene, "Substeps");
            if (substeps == null)
                throw new InvalidOperationException(Name + " scene has no substep accumulator");
            StepSeconds = (float)Member(substeps, "StepSeconds");
        }

        public void Add(string note)
        {
            long total = (long)Member(Member(Scene, "Substeps"), "Steps");
            double clock = (double)Member(Scene, "KinematicClock");
            long taken = lastSteps < 0 ? 0 : total - lastSteps;
            lastSteps = total;
            (Vector3 at, Quaternion turned, Vector3 velocity) = KeyState(Platform);
            Vector3 asked = Platform.Position;
            float covered = (float)taken * StepSeconds;
            Lines.Add(Name + " beat " + beat.ToString(CultureInfo.InvariantCulture) + note
                + " n " + taken.ToString(CultureInfo.InvariantCulture)
                + " steps " + total.ToString(CultureInfo.InvariantCulture)
                + " covered " + F(covered)
                + " clock " + D(clock)
                + " kinematic " + OnOff(PoseKinematic(Platform))
                + " handle " + ToggleHandle(Platform).ToString(CultureInfo.InvariantCulture)
                + " px " + F(at.X) + " py " + F(at.Y) + " pz " + F(at.Z)
                + " qx " + F(turned.X) + " qy " + F(turned.Y) + " qz " + F(turned.Z) + " qw " + F(turned.W)
                + " vx " + F(velocity.X) + " vy " + F(velocity.Y) + " vz " + F(velocity.Z)
                + " ax " + F(asked.X) + " ay " + F(asked.Y) + " az " + F(asked.Z)
                + " pending " + OnOff(Key.Bool(Platform, "_kinPending"))
                + " moving " + OnOff(Key.Bool(Platform, "_kinMoving"))
                + " seg " + OnOff(Key.Bool(Platform, "_segActive"))
                + " series " + OnOff(Key.Bool(Platform, "_moveKinematic"))
                + " coasted " + Key.Int(Platform, "_coasted").ToString(CultureInfo.InvariantCulture)
                + " window " + Key.Int(Platform, "_speedCount").ToString(CultureInfo.InvariantCulture)
                + " gap " + F(Key.Float(Platform, "_moveGap")));
            beat++;
        }
    }

    private static class Key
    {
        public static bool Bool(PhysicsActor actor, string name)
        {
            object value = Member(actor, name);
            if (value is not bool flag)
                throw new InvalidOperationException(name + " is not a bool");
            return flag;
        }

        public static float Float(PhysicsActor actor, string name)
        {
            object value = Member(actor, name);
            if (value is not float number)
                throw new InvalidOperationException(name + " is not a float");
            return number;
        }

        public static int Int(PhysicsActor actor, string name)
        {
            object value = Member(actor, name);
            if (value is not int number)
                throw new InvalidOperationException(name + " is not an int");
            return number;
        }
    }

    static (Vector3 Position, Quaternion Orientation, Vector3 Velocity) KeyState(PhysicsActor actor)
    {
        (Vector3 position, Quaternion orientation) = BodyPose(actor);
        object backend = Member(actor, "_backend");
        object body = Member(actor, "_body");
        MethodInfo method = backend.GetType().GetMethod("TryGetBodyState")
            ?? throw new InvalidOperationException("TryGetBodyState is missing");
        object[] args = new object[] { body, null };
        if (method.Invoke(backend, args) is not bool ok || !ok || args[1] == null)
            throw new InvalidOperationException("body state is missing");
        object velocity = Member(args[1], "LinearVelocity");
        return (position, orientation,
            new Vector3(Component(velocity, "X"), Component(velocity, "Y"), Component(velocity, "Z")));
    }

    // The pinned mechanism's own constants, read off the type so the recording carries the values a
    // port has to reproduce rather than a copy of them. JoltPrim is internal to the module.
    static string KeyConstants(KeyRun seen)
    {
        Type prim = seen.Platform.GetType();
        var text = new StringBuilder();
        KeyAppend(text, "step_seconds", seen.StepSeconds);
        KeyAppend(text, "jump_distance", KeyConstant<float>(prim, "KinematicJumpDistance"));
        KeyAppend(text, "jump_speed", KeyConstant<float>(prim, "KinematicJumpSpeed"));
        KeyAppend(text, "set_slack", KeyConstant<float>(prim, "KinematicSetSlack"));
        text.Append("speed_window ").Append(KeyConstant<int>(prim, "KinematicSpeedWindow").ToString(CultureInfo.InvariantCulture)).Append('\n');
        KeyAppend(text, "follow_band", KeyConstant<float>(prim, "KinematicFollowBand"));
        text.Append("coast_beats ").Append(KeyConstant<int>(prim, "KinematicCoastBeats").ToString(CultureInfo.InvariantCulture)).Append('\n');
        KeyAppend(text, "track_gap_beats", KeyConstant<float>(prim, "KinematicTrackGapBeats"));
        KeyAppend(text, "max_gap_seconds", (float)KeyConstant<double>(prim, "MoveMaxGapSeconds"));
        KeyAppend(text, "quiet_seconds", (float)KeyConstant<double>(prim, "MoveQuietSeconds"));
        KeyAppend(text, "first_set_speed", KeyConstant<float>(prim, "MoveFirstSetSpeed"));
        KeyAppend(text, "jump_angle", KeyConstant<float>(prim, "MoveJumpAngle"));
        return text.ToString();
    }

    static void KeyAppend(StringBuilder text, string name, float value) =>
        text.Append(name).Append(' ').Append(F(value)).Append('\n');

    static T KeyConstant<T>(Type type, string name)
    {
        object value = type.GetField(name, Stat)?.GetValue(null)
            ?? type.GetProperty(name, Stat)?.GetValue(null);
        if (value is T number)
            return number;
        throw new InvalidOperationException(name + " is not a " + typeof(T).Name + " constant on " + type.Name);
    }

    static KeyRun KeySeries(KeySeriesRun run)
    {
        var recorded = new KeyRun
        {
            Name = run.Name,
            TurnAt = run.TurnAt,
            Turn = run.Turn,
            Physical = !double.IsNaN(run.PhysicalOn),
        };
        PhysicsActor platform = null;
        Vector3 next = Vector3.Zero;
        double nextSet = 0;
        int made = 0;
        bool injected = false;
        bool rested = false;
        bool physical = false;
        bool released = false;
        int total = run.Steps.Length + (run.Steps2?.Length ?? 0);
        float duration = (float)(total * run.Interval + run.Rest + KeyTail);

        var scenario = new Scenario
        {
            Name = "keyframed-" + run.Name,
            DefaultDuration = _ => duration,
            Setup = r =>
            {
                recorded.Scene = (JoltScene)r.PhysicsScene;
                int region = (int)Member(recorded.Scene, "RegionSizeX");
                recorded.Scene.SetTerrain(new float[region * region]);
                recorded.Remember();
                platform = r.AddPart(
                    PrimitiveBaseShape.CreateBox(), new Vector3(4f, 4f, 1f),
                    new Vector3(128f, 128f, KeyPlatformZ), Quaternion.Identity, false, 7801);
                recorded.Platform = platform;
                // The harness samples its actor every heartbeat, so the platform is the run's object.
                r.Actor = platform;
                r.ActorSize = new Vector3(4f, 4f, 1f);
                next = platform.Position;
                recorded.Add("");
            },
            Input = r =>
            {
                if (platform == null)
                    return;
                recorded.Add("");
                double until = r.Now + r.Dt;
                while (nextSet < until - 1e-9 && made < run.Steps.Length)
                {
                    next += new Vector3(run.Steps[made], 0f, 0f);
                    platform.Position = next;
                    if (made == run.TurnAt)
                        platform.Orientation = run.Turn;
                    nextSet += run.Interval;
                    made++;
                }
                if (made >= run.Steps.Length && run.Steps2 != null)
                {
                    if (!rested)
                    {
                        // The quiet time of the second burst is inserted once, when the first
                        // burst is spent, so its sets are scheduled from there on.
                        rested = true;
                        nextSet += run.Rest;
                    }
                    while (nextSet < until - 1e-9 && made < total)
                    {
                        next += new Vector3(run.Steps2[made - run.Steps.Length], 0f, 0f);
                        platform.Position = next;
                        nextSet += run.Interval;
                        made++;
                    }
                }
                if (!double.IsNaN(run.PhysicalOn) && !physical && run.PhysicalOn < until - 1e-9)
                {
                    // The builder makes the prim physical while the sets are moving it.
                    // The toggle lands in the heartbeat whose window the time enters, as
                    // the sets do, and before this heartbeat's step.
                    platform.IsPhysical = true;
                    physical = true;
                }
                if (physical && !released && run.PhysicalOff < until - 1e-9)
                {
                    platform.IsPhysical = false;
                    released = true;
                }
                if (run.ZeroStep && !injected && Key.Bool(platform, "_moveKinematic"))
                {
                    // A heartbeat whose accumulator takes no step: SimulateSubsteps returns 1f before
                    // StepKinematics, so the pose the series just left waiting stays waiting.
                    recorded.Scene.Simulate(0.00001f);
                    recorded.ZeroBeat = recorded.Lines.Count;
                    recorded.Add(" step0");
                    injected = true;
                }
            },
        };
        var options = new HarnessOptions
        {
            RateHz = KeyRate,
            PhysicsRateHz = KeyPhysicsRate,
            Duration = duration,
            WarmUpStep = false,
        };
        options.Jolt["MovedPrimsCarryRiders"] = "true";
        RunResult result = Harness.Run(scenario, options);
        if (result.PhysicsRateHz != KeyPhysicsRate)
            throw new InvalidOperationException(run.Name + " physics rate was " + result.PhysicsRateHz);
        if (made != total)
            throw new InvalidOperationException(run.Name + " made " + made + " sets, wanted " + total);
        RequireKeySeries(recorded);
        return recorded;
    }

    // The recording has to say what the row closes on, or it proves nothing: the platform starts
    // fixed, the series makes it kinematic on a body of its own, some heartbeat covers more than one
    // step, the clock is the sum of those covered times, and the quiet time ends the series again on
    // a fixed body.
    static void RequireKeySeries(KeyRun recorded)
    {
        string name = recorded.Name;
        string[] beats = KeyBeats(recorded.Lines, name);
        string first = KeyNeed(recorded.Lines, name + " beat 0 ");
        if (KeyToken(first, "kinematic") != "0")
            throw new InvalidOperationException(name + " platform started kinematic " + first);
        string handle = KeyToken(first, "handle");
        int kinematic = 0, covered = 0, remade = 0, ended = 0;
        double sum = 0;
        foreach (string line in beats)
        {
            if (long.Parse(KeyToken(line, "n"), CultureInfo.InvariantCulture) > 1)
                covered++;
            sum += KeyFloatBits(KeyToken(line, "covered"));
            if (KeyToken(line, "kinematic") == "1")
            {
                kinematic++;
                if (KeyToken(line, "handle") != handle)
                {
                    handle = KeyToken(line, "handle");
                    remade++;
                }
            }
            else if (kinematic > 0)
                ended++;
        }
        if (kinematic == 0 || remade == 0)
            throw new InvalidOperationException(name + " series did not remake the platform kinematic (kinematic "
                + kinematic + ", remade " + remade + ", beats " + beats.Length + ")\n"
                + string.Join("\n", beats));
        if (covered == 0)
            throw new InvalidOperationException(name + " never covered more than one step");
        if (ended == 0)
            throw new InvalidOperationException(name + " never ended the series");
        double clock = KeyDoubleBits(KeyToken(beats[^1], "clock"));
        if (clock <= 0)
            throw new InvalidOperationException(name + " scene clock never advanced");
        if (Math.Abs(sum - clock) > 1e-9)
            throw new InvalidOperationException(name + " clock " + clock.ToString("R", CultureInfo.InvariantCulture)
                + " is not the sum of the covered times " + sum.ToString("R", CultureInfo.InvariantCulture));
        if (name == "jump")
            RequireJump(beats);
        if (recorded.TurnAt >= 0)
            RequireTurn(beats, recorded.Turn);
        if (recorded.ZeroBeat >= 0)
            RequireZeroStep(beats, recorded.ZeroBeat);
        if (name == "restart")
            RequireRestart(beats);
        if (recorded.Physical)
            RequirePhysicalToggle(beats);
    }

    // A set across the platform is not a motion: the body is put at the pose with no velocity, so
    // nothing is flung. The beat that takes it moves the body further in one heartbeat than
    // KinematicJumpDistance and leaves it at the pose with no velocity.
    static void RequireJump(string[] beats)
    {
        for (int i = 1; i < beats.Length; i++)
        {
            if (KeyToken(beats[i], "kinematic") != "1")
                continue;
            if (Math.Abs(KeyFloatBits(KeyToken(beats[i], "px")) - KeyFloatBits(KeyToken(beats[i - 1], "px"))) <= 4f)
                continue;
            if (KeyToken(beats[i], "vx") != "00000000" || KeyToken(beats[i], "vy") != "00000000"
                || KeyToken(beats[i], "vz") != "00000000")
                throw new InvalidOperationException("the jump left the body moving " + beats[i]);
            if (KeyToken(beats[i], "px") != KeyToken(beats[i], "ax"))
                throw new InvalidOperationException("the jump did not put the body at the pose " + beats[i]);
            return;
        }
        throw new InvalidOperationException("jump run never jumped further than KinematicJumpDistance");
    }

    // A turn past MoveJumpAngle onto the running series is not a motion either: the body is put
    // at the pose with the new orientation and no velocity, and the speeds are forgotten. The
    // beat that takes it carries the turn on the body, the pose exactly, zero velocity, an empty
    // speed window and the series still on, on the handle the series began; the beat before it
    // was following at speeds the turn forgets; and the series goes on after it.
    static void RequireTurn(string[] beats, Quaternion turn)
    {
        string qx = F(turn.X), qy = F(turn.Y), qz = F(turn.Z), qw = F(turn.W);
        for (int i = 1; i < beats.Length; i++)
        {
            string beat = beats[i];
            if (KeyToken(beat, "kinematic") != "1")
                continue;
            if (KeyToken(beat, "qx") != qx || KeyToken(beat, "qy") != qy
                || KeyToken(beat, "qz") != qz || KeyToken(beat, "qw") != qw)
                continue;
            if (KeyToken(beat, "vx") != "00000000" || KeyToken(beat, "vy") != "00000000"
                || KeyToken(beat, "vz") != "00000000")
                throw new InvalidOperationException("the turn left the body moving " + beat);
            if (KeyToken(beat, "px") != KeyToken(beat, "ax"))
                throw new InvalidOperationException("the turn did not put the body at the pose " + beat);
            if (KeyToken(beat, "window") != "0")
                throw new InvalidOperationException("the turn did not forget the speeds " + beat);
            if (KeyToken(beat, "moving") != "0")
                throw new InvalidOperationException("the turn left the body following " + beat);
            if (KeyToken(beat, "series") != "1")
                throw new InvalidOperationException("the turn ended the series " + beat);
            if (KeyToken(beat, "handle") != KeyToken(beats[i - 1], "handle"))
                throw new InvalidOperationException("the turn remade the body " + beat);
            if (KeyToken(beats[i - 1], "window") == "0")
                throw new InvalidOperationException("the body was not following before the turn " + beats[i - 1]);
            for (int j = i + 1; j < beats.Length; j++)
            {
                if (KeyToken(beats[j], "kinematic") == "1" && KeyToken(beats[j], "window") != "0")
                    return;   // the series goes on at new speeds
            }
            throw new InvalidOperationException("the series never went on after the turn");
        }
        throw new InvalidOperationException("turn run never turned the body past MoveJumpAngle");
    }

    // The heartbeat that takes no step leaves the body, the scene clock and the waiting pose alone;
    // the next heartbeat carries the pose out over the time its steps cover.
    static void RequireZeroStep(string[] beats, int zero)
    {
        if (zero <= 0 || zero >= beats.Length)
            throw new InvalidOperationException("the zero-step beat is not in the run");
        string held = beats[zero];
        string before = beats[zero - 1];
        string after = beats[zero + 1 < beats.Length ? zero + 1 : zero - 1];
        if (!held.Contains(" step0 ", StringComparison.Ordinal))
            throw new InvalidOperationException("the injected beat is not marked " + held);
        if (KeyToken(held, "n") != "0")
            throw new InvalidOperationException("the injected heartbeat took " + KeyToken(held, "n") + " steps");
        if (KeyToken(held, "pending") != "1")
            throw new InvalidOperationException("the waiting pose was not waiting " + held);
        if (KeyPose(held) != KeyPose(before))
            throw new InvalidOperationException("the heartbeat that took no step moved the body");
        if (KeyToken(held, "clock") != KeyToken(before, "clock"))
            throw new InvalidOperationException("the heartbeat that took no step moved the clock");
        if (KeyToken(after, "n") == "0")
            throw new InvalidOperationException("the next heartbeat took no step");
        if (KeyPose(after) == KeyPose(held))
            throw new InvalidOperationException("the next heartbeat left the body where it was");
        if (KeyFloatBits(KeyToken(after, "covered")) <= KeyFloatBits(KeyToken(held, "covered")))
            throw new InvalidOperationException("the next heartbeat covered no more time");
    }

    // The quiet time ended the first series on a fixed body (EndMove clears _moveKinematic and
    // SyncKinematicBody makes the body static again), and the second burst of sets begins another
    // one: the first kinematic beat after the end is the new series on a body of its own, a handle
    // the end did not have, the body moves on it, and the quiet time ends it again. A move state
    // that outlived the first series would route the burst's sets to a pose nobody steps and leave
    // every beat after the end fixed.
    static void RequireRestart(string[] beats)
    {
        int end = -1;
        for (int i = 1; i < beats.Length; i++)
        {
            if (KeyToken(beats[i - 1], "kinematic") == "1" && KeyToken(beats[i], "kinematic") == "0")
            {
                end = i;
                break;
            }
        }
        if (end < 0)
            throw new InvalidOperationException("the first series never ended on a fixed body");
        int restart = -1;
        for (int i = end + 1; i < beats.Length; i++)
        {
            if (KeyToken(beats[i], "kinematic") == "1")
            {
                restart = i;
                break;
            }
        }
        if (restart < 0)
            throw new InvalidOperationException("no second series began after the end at beat " + end);
        if (KeyToken(beats[restart], "handle") == KeyToken(beats[end], "handle"))
            throw new InvalidOperationException("the second series did not remake the body " + beats[restart]);
        bool moved = false;
        bool reended = false;
        for (int i = restart; i < beats.Length; i++)
        {
            if (KeyToken(beats[i], "kinematic") == "0")
            {
                reended = true;
                break;
            }
            if (KeyFloatBits(KeyToken(beats[i], "px")) != KeyFloatBits(KeyToken(beats[restart], "px")))
                moved = true;
        }
        if (!moved)
            throw new InvalidOperationException("the second series never moved the body");
        if (!reended)
            throw new InvalidOperationException("the second series never ended on a fixed body");
    }

    // A physical toggle inside a running series, and the set after it. While the prim
    // is physical the body is a dynamic one and the series is kept: `_moveKinematic`
    // survives RecreateBody, its writers being the hint setter, NoteMoveSet and
    // EndMove (JoltPrim.Kinematic.cs 112, 250, 254, 354), so `series 1` is on every
    // beat of the window and on the beats after it. CreateBodyInternal 571-574 makes
    // the body where the object is with the velocity the actor carries, which is none
    // here because no drain ever wrote one for a prim that has never been physical
    // (ApplyStepState 682-683 returns at once for a kinematic body, and a static one
    // is never active), so the body holds the pose's x and falls in z with nothing in
    // x or y. Toggled back, 604-612 makes a kinematic
    // body at rest on a handle of its own, where the fall left it, and the next set is
    // only a pose the body glides to from there. A port that drops the series across
    // the toggle leaves the body kinematic with no move to follow: it never ends, and
    // the set only moves it. One that recreates where the body trailed puts it a step
    // behind the object. One that carries the move velocity into the dynamic body
    // moves it in x, and one that keeps the fall's velocity in the kinematic body
    // leaves it moving.
    static void RequirePhysicalToggle(string[] beats)
    {
        int on = -1;
        for (int i = 1; i < beats.Length; i++)
        {
            if (KeyToken(beats[i - 1], "kinematic") == "1" && KeyToken(beats[i], "kinematic") == "0")
            {
                on = i;
                break;
            }
        }
        int off = -1;
        for (int i = on + 1; i < beats.Length; i++)
        {
            if (KeyToken(beats[i - 1], "kinematic") == "0" && KeyToken(beats[i], "kinematic") == "1")
            {
                off = i;
                break;
            }
        }
        if (on < 1 || off < 0)
            throw new InvalidOperationException("the toggle run never went physical and back inside its series");
        string before = beats[on - 1];
        foreach (string beat in beats[on..off])
        {
            if (KeyToken(beat, "series") != "1")
                throw new InvalidOperationException("the physical window ended the series " + beat);
            if (KeyToken(beat, "handle") == KeyToken(before, "handle"))
                throw new InvalidOperationException("the toggle did not remake the body " + beat);
            if (KeyToken(beat, "vx") != "00000000" || KeyToken(beat, "vy") != "00000000")
                throw new InvalidOperationException("the dynamic body carried the move velocity " + beat);
            if (KeyToken(beat, "px") != KeyToken(before, "ax"))
                throw new InvalidOperationException("the body was not made where the object is " + beat);
            if (KeyToken(beat, "px") != KeyToken(beat, "ax"))
                throw new InvalidOperationException("the physical actor is not the body " + beat);
            if (KeyFloatBits(KeyToken(beat, "pz")) >= KeyFloatBits(KeyToken(before, "pz")))
                throw new InvalidOperationException("the dynamic body did not fall " + beat);
        }
        string back = beats[off];
        if (KeyToken(back, "series") != "1")
            throw new InvalidOperationException("the series did not survive the toggle " + back);
        if (KeyToken(back, "handle") == KeyToken(beats[on], "handle"))
            throw new InvalidOperationException("the toggle back did not remake the body " + back);
        if (KeyToken(back, "vx") != "00000000" || KeyToken(back, "vy") != "00000000"
            || KeyToken(back, "vz") != "00000000")
            throw new InvalidOperationException("the kinematic body was not made at rest " + back);
        bool moved = false;
        bool ended = false;
        for (int i = off + 1; i < beats.Length; i++)
        {
            if (KeyToken(beats[i], "kinematic") == "0")
            {
                ended = true;
                break;
            }
            if (KeyFloatBits(KeyToken(beats[i], "px")) != KeyFloatBits(KeyToken(back, "px")))
                moved = true;
        }
        if (!moved)
            throw new InvalidOperationException("the body never moved after the toggle");
        if (!ended)
            throw new InvalidOperationException("the series never ended after the toggle");
    }

    static string[] KeyBeats(List<string> lines, string name) =>
        lines.FindAll(line => line.StartsWith(name + " beat ", StringComparison.Ordinal)).ToArray();

    static string KeyNeed(List<string> lines, string prefix)
    {
        foreach (string line in lines)
            if (line.StartsWith(prefix, StringComparison.Ordinal))
                return line;
        throw new InvalidOperationException("missing " + prefix);
    }

    static string KeyToken(string line, string key)
    {
        int at = line.IndexOf(" " + key + " ", StringComparison.Ordinal);
        if (at < 0)
            throw new InvalidOperationException(key + " missing");
        int start = at + key.Length + 2;
        int end = line.IndexOf(' ', start);
        return end < 0 ? line[start..] : line[start..end];
    }

    static float KeyFloatBits(string hex) =>
        BitConverter.Int32BitsToSingle(unchecked((int)uint.Parse(hex, NumberStyles.HexNumber)));

    static double KeyDoubleBits(string hex) =>
        BitConverter.Int64BitsToDouble(unchecked((long)ulong.Parse(hex, NumberStyles.HexNumber)));

    static string KeyPose(string line)
    {
        int from = line.IndexOf(" px ", StringComparison.Ordinal);
        int to = line.IndexOf(" vx ", StringComparison.Ordinal);
        return line[from..to];
    }
}
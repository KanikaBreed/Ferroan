// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// Q180 (P3.60): a fast body against a thin solid, then the same body against a
// detector. Each case drives one JoltPhysicsBackend directly - Initialize, the
// statics, the ball, ActivateBody, then Step heartbeats - so the drained
// ContactReports are exactly what PushContact built (JoltPhysicsBackend.cs
// 1607-1679, the report at 1641-1679, the sensor-pair mark at 1614-1616) plus
// the begins the sensor sweep of fast bodies raises (BeginSensorSweep /
// FinishSensorSweep, 3489-3570) in the update order StepCore holds
// (UpdateCastBySpeed, BeginSensorSweep, Update2, FinishSensorSweep,
// 5148-5175). The End phase is not this row: the ring holds it, and this
// recording counts only the Begin and Persist reports, as the Rust scene
// collects only those and the scene-contacts recording does.
//
// Speed-triggered casting (WhenFast, JoltPrim.cs 529 gives every physical prim):
// UpdateCastBySpeed (2901-2928) makes a body LinearCast for an update only when
// its speed would carry it further in one collision step than
// LinearCastThreshold x the shape's inner radius - the test Jolt itself makes
// in PhysicsSystem::JobIntegrateVelocity - and Discrete otherwise. The ball is
// shot slow for three beats (3 m/s: 0.045 m of travel per collision step, under
// its 0.075 m threshold) and then fast (50 m/s: 0.758 m, over), so the per-beat
// motion-quality readback (BodyMotionQualityForTest, 2930-2936, through
// reflection: 0 Discrete, 1 LinearCast) must show 0 0 0 1 1 ... An always-cast
// or a never-cast port fails the fixture's own assertions.
//
// The sensor sweep: Jolt finds a sensor's contact only where a body overlaps it
// at a collision step's start (the comment at 3448-3460), so a thin detector
// crossed entirely between samples raises nothing from the engine. The sweep
// notes each awake Dynamic-layer body that would travel more than
// SensorSweepMinTravel (0.1 m) in the update, casts its shape from where it was
// to where the update left it against the Sensor query filter, and raises a
// begin for each sensor the path passed, the engine did not report in this
// update, and the body does not overlap where it ended (3517-3570). The
// detector case is the harness's thin volume-detect slab (TunnelScenarios.cs
// 165-176, ThinSlab 0.1) with the wall 2 m beyond it (tunnel-vd-wall,
// 143-158) and a phantom box on the path (PhantomScenarios): at 50 m/s the
// ball crosses the 0.1 m slab wholly between collision steps, the sweep raises
// the begin, and the assertions below require both that raise and a later
// engine-raised begin for the same pair on the return crossing - the engine's
// own report marks the pair (1614-1616) so the sweep does not raise it twice.
// A second thin detector at 127.325 sits on the return beat's end-overlap
// window: that beat's collision steps all start outside it and the update ends
// inside it, so the sweep's path crosses the detector and the end-overlap
// probe (3541-3548) skips it, and the engine raises its begin in the next
// update, whose first substep starts inside the window. The phantom is hit by
// the sensor-filter cast and skipped (its layer is not Sensor), and the ball
// is deflected by neither detector nor phantom: a notification is distinct
// from a physical deflection.
//
// The settings are the shipped [Jolt] values the Rust region scene carries:
// gravity -9.80665, 6 collision steps, 20 velocity and 2 position iterations,
// the wood ball the harness gives a simulator prim (friction 0.6, restitution
// 0.5, damping 0.02/0.05, density 10, WhenFast CCD, created asleep and
// activated before the first step). The inputs and every report field are
// recorded as float bits; two reads must match, and the native is the
// deterministic linux-x64 anchor or the run skips.

using System.Globalization;
using System.Numerics;
using System.Reflection;
using System.Text;
using OpenSim.Region.PhysicsModules.Jolt.Backend;

namespace Ferroan.JoltConfigOracle;

static partial class RecordOracle
{
    const int FastBodyBeatsWall = 12;
    const int FastBodyBeatsDetector = 16;
    const float FastBodyHeartbeat = 1f / 11f;
    const int FastBodyFastBeat = 3;   // the beat whose step first runs the ball fast
    const float FastBodySlowSpeed = 3f;
    const float FastBodyFastSpeed = 50f;
    const float FastBodyBallRadius = 0.1f;
    const float FastBodyGround = 25f;   // the harness course's level ground (Harness.Ground)

    internal static string FastBodyText()
    {
        string first = CaptureFastBody();
        string second = CaptureFastBody();
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("fast body differed between two reads");
        return first;
    }

    static string CaptureFastBody()
    {
        NativeIdentity native = RequireAnchor();
        var text = new StringBuilder();
        text.Append("format 1\n");
        text.Append("channel backend\n");
        text.Append("scenario fast-body\n");
        text.Append("baseline ").Append(Baseline).Append('\n');
        text.Append("source JoltPhysicsBackend.cs 2887-2898\n");
        text.Append("source_cast JoltPhysicsBackend.cs 2901-2936\n");
        text.Append("source_sweep JoltPhysicsBackend.cs 3448-3570\n");
        text.Append("source_order JoltPhysicsBackend.cs 5148-5175\n");
        text.Append("source_mark JoltPhysicsBackend.cs 1607-1626\n");
        text.Append("source_report JoltPhysicsBackend.cs 1641-1706\n");
        text.Append("source_test_tunnel FastObjectTests.cs 62-88\n");
        text.Append("source_test_slab FastObjectTests.cs 90-103\n");
        text.Append("source_harness TunnelScenarios.cs 143-176\n");
        text.Append("native_file ").Append(native.File).Append('\n');
        text.Append("native_size ").Append(native.Bytes.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("native_sha256 ").Append(native.Sha256).Append('\n');
        text.Append("native_rid ").Append(native.Rid).Append('\n');
        text.Append("native_origin ").Append(native.Origin).Append('\n');
        text.Append("heartbeat ").Append(F(FastBodyHeartbeat)).Append('\n');
        text.Append("collision_steps 6\n");
        // Gravity is the pin's own: this oracle never sets it, so the run
        // takes PhysicsBackendSettings.Default.Gravity (IPhysicsBackend.cs
        // 1188: -9.80665 m/s^2). Read it back so the header records the
        // pin's value, the way position_iterations and
        // min_velocity_for_restitution do.
        text.Append("gravity_z ").Append(F(PhysicsBackendSettings.Default.Gravity.Z)).Append('\n');
        text.Append("velocity_iterations 20\n");
        // The two values below are the pin's own, not this file's: the case
        // settings take position iterations from PhysicsBackendSettings.Default
        // (IPhysicsBackend.cs 1195: 2), and the backend gates restitution on
        // its private MinVelocityForRestitution (JoltPhysicsBackend.cs 723:
        // 1.0f). Read both back so the header records what the pin holds -
        // the way the cases record the cast threshold and the sweep constant -
        // and the Rust tie to the port's constants measures the pin.
        text.Append("position_iterations ")
            .Append(PhysicsBackendSettings.Default.PositionIterations.ToString(CultureInfo.InvariantCulture))
            .Append('\n');
        text.Append("speculative_contact ").Append(F(0.02f)).Append('\n');
        text.Append("sleep_velocity ").Append(F(0.03f)).Append('\n');
        object minVelField = typeof(JoltPhysicsBackend)
            .GetField("MinVelocityForRestitution", BindingFlags.Static | BindingFlags.NonPublic)
            ?.GetValue(null)
            ?? throw new InvalidOperationException("MinVelocityForRestitution is missing");
        text.Append("min_velocity_for_restitution ").Append(F((float)minVelField)).Append('\n');
        AppendFastBodyCase(text, "wall", FastBodyBeatsWall, 128f, false);
        AppendFastBodyCase(text, "detector", FastBodyBeatsDetector, 130f, true);
        ConfirmLoaded(native);
        return text.ToString().Replace("\r\n", "\n");
    }

    // One case: the ball at (125.85, 128, 28) - its front StartGap 2 m before
    // the face at 127.95, the harness's shot placement (TunnelScenarios.cs
    // 43-48) - shot slow for the first FastBodyFastBeat beats and fast after.
    // The wall case has the 0.1 m wall at 128 (tunnel-wall-10cm). The detector
    // case adds the thin sensor slab at 128 (tunnel-vd-slab), the second thin
    // sensor slab at 127.325, the phantom box at 126.9 on the path, and moves
    // the wall to 130 (tunnel-vd-wall's wall beyond the slab). Every static is
    // the wood box the harness gives a simulator prim. The per-beat lines: n
    // the reports kept, q the ball's
    // motion quality as Jolt holds it after the step, a the backend's active
    // body count, c the sensor crossings the sweep has raised so far; then the
    // ball's post-step state; then the reports (Begin and Persist, in ring
    // order: the engine's during the update, the sweep's after it).
    static void AppendFastBodyCase(StringBuilder text, string name, int beats, float wallX, bool detector)
    {
        var settings = PhysicsBackendSettings.Default;
        settings.VelocityIterations = 20;
        settings.CollisionSteps = 6;
        settings.SpeculativeContactDistance = 0.02f;
        settings.SleepVelocityThreshold = 0.03f;
        var backend = new JoltPhysicsBackend();
        try
        {
            backend.Initialize(settings);

            // The effective cast threshold and the sweep constant the backend holds.
            float threshold = (float)Member(backend, "_linearCastThreshold");
            object minTravelField = backend.GetType()
                .GetField("SensorSweepMinTravel", BindingFlags.Static | BindingFlags.NonPublic)
                ?.GetValue(null)
                ?? throw new InvalidOperationException("SensorSweepMinTravel is missing");

            BodyId wall = CreateFastBodyStatic(backend, name + " wall", new Vector3(0.05f, 3f, 3f), new Vector3(wallX, 128f, FastBodyGround + 3f), PhysicsLayer.Static, false);
            BodyId slab = default;
            BodyId slab2 = default;
            BodyId phantom = default;
            if (detector)
            {
                slab = CreateFastBodyStatic(backend, name + " slab", new Vector3(0.05f, 3f, 3f), new Vector3(128f, 128f, FastBodyGround + 3f), PhysicsLayer.Sensor, true);
                // The second detector's window straddles the return beat's end:
                // every collision step of that beat starts outside it and the
                // update's end lands inside, so the sweep's end-overlap probe
                // skips it and the engine raises its begin in the next update.
                slab2 = CreateFastBodyStatic(backend, name + " slab2", new Vector3(0.05f, 3f, 3f), new Vector3(127.325f, 128f, FastBodyGround + 3f), PhysicsLayer.Sensor, true);
                phantom = CreateFastBodyStatic(backend, name + " phantom", new Vector3(0.25f, 3f, 3f), new Vector3(126.9f, 128f, FastBodyGround + 3f), PhysicsLayer.Phantom, false);
            }

            ShapeId ballShape = backend.CreateSphereShape(FastBodyBallRadius);
            BodyDesc ballDesc = BodyDesc.Default;
            ballDesc.Shape = ballShape;
            ballDesc.Position = new Vector3(125.85f, 128f, FastBodyGround + 3f);
            ballDesc.MotionType = BodyMotionType.Dynamic;
            ballDesc.Layer = PhysicsLayer.Dynamic;
            ballDesc.Friction = 0.6f;
            ballDesc.Restitution = 0.5f;
            ballDesc.LinearDamping = 0.02f;
            ballDesc.AngularDamping = 0.05f;
            ballDesc.GravityFactor = 1f;
            ballDesc.Mass = 0f;
            ballDesc.Density = 10f;
            ballDesc.Ccd = ContinuousCollision.WhenFast;
            ballDesc.StartActive = false;
            ballDesc.WantsContactEvents = true;
            BodyId ball = backend.CreateBody(ballDesc);
            if (!ball.IsValid)
                throw new InvalidOperationException(name + " ball was refused");
            backend.ActivateBody(ball);

            float castThreshold = threshold * FastBodyBallRadius;
            text.Append("case ").Append(name).Append('\n');
            text.Append("ball_radius ").Append(F(FastBodyBallRadius)).Append('\n');
            text.Append("ball_pos ").Append(F(125.85f)).Append(' ').Append(F(128f)).Append(' ').Append(F(FastBodyGround + 3f)).Append('\n');
            text.Append("ball_friction ").Append(F(0.6f)).Append('\n');
            text.Append("ball_restitution ").Append(F(0.5f)).Append('\n');
            text.Append("ball_lin_damping ").Append(F(0.02f)).Append('\n');
            text.Append("ball_ang_damping ").Append(F(0.05f)).Append('\n');
            text.Append("ball_density ").Append(F(10f)).Append('\n');
            text.Append("ball_mass ").Append(F(backend.GetBodyMass(ball))).Append('\n');
            text.Append("ball_gravity_factor ").Append(F(1f)).Append('\n');
            text.Append("ball_wants 1\n");
            text.Append("ball_ccd when-fast\n");
            text.Append("slow_speed ").Append(F(FastBodySlowSpeed)).Append('\n');
            text.Append("fast_speed ").Append(F(FastBodyFastSpeed)).Append('\n');
            text.Append("fast_beat ").Append(FastBodyFastBeat.ToString(CultureInfo.InvariantCulture)).Append('\n');
            text.Append("collision_step_seconds ").Append(F(FastBodyHeartbeat / 6f)).Append('\n');
            text.Append("cast_threshold ").Append(F(threshold)).Append('\n');
            text.Append("cast_inner_radius ").Append(F(FastBodyBallRadius)).Append('\n');
            text.Append("cast_travel_slow ").Append(F(FastBodySlowSpeed * (FastBodyHeartbeat / 6f))).Append('\n');
            text.Append("cast_travel_fast ").Append(F(FastBodyFastSpeed * (FastBodyHeartbeat / 6f))).Append('\n');
            text.Append("sensor_sweep_min_travel ").Append(F((float)minTravelField)).Append('\n');
            text.Append("wall_half ").Append(F(0.05f)).Append(' ').Append(F(3f)).Append(' ').Append(F(3f)).Append('\n');
            text.Append("wall_pos ").Append(F(wallX)).Append(' ').Append(F(128f)).Append(' ').Append(F(FastBodyGround + 3f)).Append('\n');
            if (detector)
            {
                text.Append("slab_half ").Append(F(0.05f)).Append(' ').Append(F(3f)).Append(' ').Append(F(3f)).Append('\n');
                text.Append("slab_pos ").Append(F(128f)).Append(' ').Append(F(128f)).Append(' ').Append(F(FastBodyGround + 3f)).Append('\n');
                text.Append("slab_layer sensor\n");
                text.Append("slab2_half ").Append(F(0.05f)).Append(' ').Append(F(3f)).Append(' ').Append(F(3f)).Append('\n');
                text.Append("slab2_pos ").Append(F(127.325f)).Append(' ').Append(F(128f)).Append(' ').Append(F(FastBodyGround + 3f)).Append('\n');
                text.Append("slab2_layer sensor\n");
                text.Append("phantom_half ").Append(F(0.25f)).Append(' ').Append(F(3f)).Append(' ').Append(F(3f)).Append('\n');
                text.Append("phantom_pos ").Append(F(126.9f)).Append(' ').Append(F(128f)).Append(' ').Append(F(FastBodyGround + 3f)).Append('\n');
                text.Append("phantom_layer phantom\n");
            }
            text.Append("wall_handle ").Append(wall.Value.ToString("X8", CultureInfo.InvariantCulture)).Append('\n');
            text.Append("ball_handle ").Append(ball.Value.ToString("X8", CultureInfo.InvariantCulture)).Append('\n');
            if (detector)
            {
                text.Append("slab_handle ").Append(slab.Value.ToString("X8", CultureInfo.InvariantCulture)).Append('\n');
                text.Append("slab2_handle ").Append(slab2.Value.ToString("X8", CultureInfo.InvariantCulture)).Append('\n');
                text.Append("phantom_handle ").Append(phantom.Value.ToString("X8", CultureInfo.InvariantCulture)).Append('\n');
            }
            text.Append("beats ").Append(beats.ToString(CultureInfo.InvariantCulture)).Append('\n');

            var slow = new Vector3(FastBodySlowSpeed, 0f, 0f);
            var fast = new Vector3(FastBodyFastSpeed, 0f, 0f);
            var bodyBuf = new BodyState[64];
            var charBuf = new CharacterState[8];
            var contactBuf = new ContactReport[64];
            long crossings = 0;
            long sweepSlabBegins = 0;   // first slab's pair begins on beats whose crossings rose
            long engineSlabBegins = 0;  // first slab's pair begins on beats whose crossings did not rise
            long slab2Begins = 0;       // second slab's pair begins at all
            long engineSlab2Begins = 0; // second slab's pair begins on beats whose crossings did not rise
            for (int beat = 0; beat < beats; beat++)
            {
                if (beat == 0)
                    backend.SetBodyLinearVelocity(ball, slow);
                if (beat == FastBodyFastBeat)
                    backend.SetBodyLinearVelocity(ball, fast);
                StepResult result = backend.Step(FastBodyHeartbeat, bodyBuf, charBuf, contactBuf);
                if (result.BodyBufferOverflowed || result.ContactBufferOverflowed)
                    throw new InvalidOperationException(name + " beat " + beat.ToString(CultureInfo.InvariantCulture) + " overflowed a buffer");
                int quality = FastBodyMotionQuality(backend, ball);
                long raised = FastBodyCrossings(backend);
                BodyState state = default;
                bool found = false;
                for (int i = 0; i < result.BodyUpdateCount; i++)
                {
                    if (bodyBuf[i].Body.Value == ball.Value)
                    {
                        state = bodyBuf[i];
                        found = true;
                        break;
                    }
                }
                if (!found)
                    throw new InvalidOperationException(name + " beat " + beat.ToString(CultureInfo.InvariantCulture) + " has no ball state");
                // The speed-triggered cast: slow beats stay Discrete, the fast
                // beat and every beat after it LinearCast (the ball never slows
                // under the threshold again).
                bool fastNow = beat >= FastBodyFastBeat;
                if (quality != (fastNow ? 1 : 0))
                    throw new InvalidOperationException(name + " beat " + beat.ToString(CultureInfo.InvariantCulture) + " motion quality is " + quality.ToString(CultureInfo.InvariantCulture) + ", expected " + (fastNow ? 1 : 0));
                // No tunnel: the ball never passes the wall's far face.
                if (state.Position.X > wallX + 0.05f)
                    throw new InvalidOperationException(name + " beat " + beat.ToString(CultureInfo.InvariantCulture) + " tunneled the wall at x " + state.Position.X.ToString("R", CultureInfo.InvariantCulture));

                var lines = new List<string>();
                int kept = 0;
                for (int i = 0; i < result.ContactCount; i++)
                {
                    ContactReport report = contactBuf[i];
                    if (report.Phase == ContactPhase.End)
                        continue;   // not this row; the dispatch rows carry it
                    if (report.Phase != ContactPhase.Begin && report.Phase != ContactPhase.Persist)
                        throw new InvalidOperationException(name + " reported an unknown phase");
                    if (kept >= contactBuf.Length)
                        throw new InvalidOperationException(name + " beat " + beat.ToString(CultureInfo.InvariantCulture) + " filled the report buffer");
                    var line = new StringBuilder();
                    line.Append("report i=").Append(kept.ToString(CultureInfo.InvariantCulture));
                    line.Append(" phase=").Append(report.Phase == ContactPhase.Begin ? "begin" : "persist");
                    line.Append(" a=").Append(report.BodyA.Value.ToString("X8", CultureInfo.InvariantCulture));
                    line.Append(" b=").Append(report.BodyB.Value.ToString("X8", CultureInfo.InvariantCulture));
                    line.Append(" px=").Append(F(report.Point.X));
                    line.Append(" py=").Append(F(report.Point.Y));
                    line.Append(" pz=").Append(F(report.Point.Z));
                    line.Append(" nx=").Append(F(report.Normal.X));
                    line.Append(" ny=").Append(F(report.Normal.Y));
                    line.Append(" nz=").Append(F(report.Normal.Z));
                    line.Append(" speed=").Append(F(report.RelativeSpeed));
                    line.Append(" impulse=").Append(F(report.Impulse));
                    lines.Add(line.ToString());
                    kept++;
                    if (detector && report.Phase == ContactPhase.Begin)
                    {
                        // Classify by pair; the crossings counter rises on the beat
                        // the sweep raises, so a beat can carry engine and sweep
                        // begins together (the second slab's engine begin shares
                        // the first slab's raising beat).
                        bool first = (report.BodyA.Value == ball.Value && report.BodyB.Value == slab.Value)
                                  || (report.BodyA.Value == slab.Value && report.BodyB.Value == ball.Value);
                        bool second = (report.BodyA.Value == ball.Value && report.BodyB.Value == slab2.Value)
                                   || (report.BodyA.Value == slab2.Value && report.BodyB.Value == ball.Value);
                        if (first)
                        {
                            if (raised > crossings)
                                sweepSlabBegins++;
                            else
                                engineSlabBegins++;
                        }
                        else if (second)
                        {
                            slab2Begins++;
                            if (raised <= crossings)
                                engineSlab2Begins++;
                        }
                    }
                }
                crossings = raised;
                text.Append("beat ").Append(beat.ToString(CultureInfo.InvariantCulture))
                    .Append(" n ").Append(kept.ToString(CultureInfo.InvariantCulture))
                    .Append(" q ").Append(quality.ToString(CultureInfo.InvariantCulture))
                    .Append(" a ").Append(result.ActiveBodyCount.ToString(CultureInfo.InvariantCulture))
                    .Append(" c ").Append(raised.ToString(CultureInfo.InvariantCulture)).Append('\n');
                text.Append("state px=").Append(F(state.Position.X)).Append(' ')
                    .Append(F(state.Position.Y)).Append(' ').Append(F(state.Position.Z)).Append('\n');
                text.Append("state rot ").Append(F(state.Orientation.X)).Append(' ').Append(F(state.Orientation.Y)).Append(' ')
                    .Append(F(state.Orientation.Z)).Append(' ').Append(F(state.Orientation.W)).Append('\n');
                text.Append("state vel ").Append(F(state.LinearVelocity.X)).Append(' ').Append(F(state.LinearVelocity.Y)).Append(' ')
                    .Append(F(state.LinearVelocity.Z)).Append(' ')
                    .Append("flags ").Append(((byte)state.Flags).ToString(CultureInfo.InvariantCulture)).Append('\n');
                foreach (string line in lines)
                    text.Append(line).Append('\n');
            }

            if (detector)
            {
                // The row closes on the sweep raising what the engine missed, on
                // the engine's own report marking the pair so the sweep does not
                // raise it twice, and on the second detector raising no begin of
                // its own through the sweep: it is crossed by the return beat's
                // path but overlapped where that beat ends, so only the engine's
                // raises count for it (at least two: the inbound substep and the
                // next update's first substep).
                if (sweepSlabBegins < 1)
                    throw new InvalidOperationException(name + ": the sweep raised no sensor begin (slab sweep " + sweepSlabBegins.ToString(CultureInfo.InvariantCulture) + ", slab engine " + engineSlabBegins.ToString(CultureInfo.InvariantCulture) + ", slab2 " + slab2Begins.ToString(CultureInfo.InvariantCulture) + ")");
                if (engineSlabBegins < 1)
                    throw new InvalidOperationException(name + ": the engine raised no sensor begin for the marked pair (slab sweep " + sweepSlabBegins.ToString(CultureInfo.InvariantCulture) + ", slab engine " + engineSlabBegins.ToString(CultureInfo.InvariantCulture) + ")");
                if (slab2Begins < 2 || engineSlab2Begins < 1)
                    throw new InvalidOperationException(name + ": the second detector raised no engine begins (slab2 " + slab2Begins.ToString(CultureInfo.InvariantCulture) + ", engine " + engineSlab2Begins.ToString(CultureInfo.InvariantCulture) + ")");
            }
        }
        finally
        {
            backend.Dispose();
        }
    }

    static BodyId CreateFastBodyStatic(JoltPhysicsBackend backend, string what, Vector3 half, Vector3 position, PhysicsLayer layer, bool sensor)
    {
        ShapeId shape = backend.CreateBoxShape(half);
        BodyDesc desc = BodyDesc.Default;
        desc.Shape = shape;
        desc.Position = position;
        desc.MotionType = BodyMotionType.Static;
        desc.Layer = layer;
        desc.Friction = 0.6f;
        desc.Restitution = 0.5f;
        desc.IsSensor = sensor;
        BodyId body = backend.CreateBody(desc);
        if (!body.IsValid)
            throw new InvalidOperationException(what + " was refused");
        return body;
    }

    static int FastBodyMotionQuality(JoltPhysicsBackend backend, BodyId ball)
    {
        // BodyMotionQualityForTest is internal to the backend's test-visible
        // assemblies; the oracle reads it through reflection, the same way the
        // recording reads the backend's private cast threshold.
        MethodInfo method = backend.GetType().GetMethod("BodyMotionQualityForTest", BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic)
            ?? throw new InvalidOperationException("BodyMotionQualityForTest is missing");
        object value = method.Invoke(backend, new object[] { ball })
            ?? throw new InvalidOperationException("BodyMotionQualityForTest returned null");
        return value is int quality ? quality : throw new InvalidOperationException("BodyMotionQualityForTest is not an int");
    }

    static long FastBodyCrossings(JoltPhysicsBackend backend)
    {
        PropertyInfo property = backend.GetType().GetProperty("SensorCrossingsRaised", BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic)
            ?? throw new InvalidOperationException("SensorCrossingsRaised is missing");
        object value = property.GetValue(backend)
            ?? throw new InvalidOperationException("SensorCrossingsRaised returned null");
        return value is long crossings ? crossings : throw new InvalidOperationException("SensorCrossingsRaised is not a long");
    }
}
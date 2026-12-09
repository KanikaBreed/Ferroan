// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// One explicit convex hull at rest (P3.8, Q134). A physical cut-box part of
// shape type CONVEX is the case `JoltPrim.CookAsHull` and `UseHullList`
// (JoltPrim.cs 247-262) single out: `CookMeshShape` (JoltScene.cs 1282-1310)
// passes `useHullList` false, so `CookMeshShapeCore` (1546-1712) skips the
// hull list and the cells and cooks `backend.CreateConvexHullShape(points)`
// (JoltPhysicsBackend.cs 1743-1756) on every mesher point at the scene's
// `MeshLod` 32: one hull, kind "hull(mesher)". The body is dynamic, created
// inert, woken at the top of the next Simulate
// (`DrainPendingActivation`, JoltScene.cs 2752-2760), and its mass is
// `ComputeMass` - the hull's `GetShapeVolume` (2693-2701) times the SOP
// density 1000 scaled by 0.01, floored at 1e-3 (JoltPhysicsBackend.cs
// 2192-2199). The part falls 1 m onto the flat 25 m ground as the harness's
// rest-ground does (RestingContactAndBounceTests.cs 93-112) and is watched
// to sleep by the run's deadline (a second inside its end), the rest channel's criterion, met at 42/11 s.
// The cut-box parameters are the cells fixture's (ProfileBegin 9375, size
// 2 x 3 x 4 m); its rings are Meshmerizer.TryGetPrimProfileRings
// (Meshmerizer.cs 786-814). The recording names the mesher's vertex count,
// the hull's volume bits and the body's mass bits, then the sleep index,
// time, pose, velocity and angular velocity, and the end pose that shows
// the rest holds. The single-hull fallback after failed cells is P3.72 and
// the physical cut prim of the default type is P3.9; neither is cooked here.
// It writes fixtures/jolt-record/convex.txt.
// The pinned checkout is not modified.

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
    const float ConvexDuration = 10f;
    const float ConvexMarginSeconds = 1f;
    const float ConvexGround = 25f;
    const uint ConvexLocal = 5201;
    const int ConvexBeats = 110;

    static string ConvexText()
    {
        string first = CaptureConvex();
        string second = CaptureConvex();
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("convex recording differed between two reads");
        return first;
    }

    static string CaptureConvex()
    {
        PrimitiveBaseShape pbs = PrimitiveBaseShape.CreateBox();
        pbs.ProfileBegin = 9375;
        Vector3 size = new(2f, 3f, 4f);
        Vector3 start = new(128f, 128f, 0f);
        PhysicsActor actor = null;
        float ground = float.NaN;
        float heartbeat = float.NaN;
        float gravityZ = float.NaN;
        string kind = null;
        int hulls = -1;
        int points = -1;
        float volume = float.NaN;
        float mass = float.NaN;
        double sleptAt = double.NaN;
        int sleepSample = -1;
        Vector3 sleepPos = default;
        Vector3 sleepVel = default;
        Vector3 sleepAng = default;
        bool wasAwake = false;

        var scenario = new Scenario
        {
            Name = "convex",
            Description = "A physical 2 x 3 x 4 m cut-box part of shape type CONVEX is one hull of the mesher's points, weighs its hull volume, falls 1 m onto the flat 25 m ground and sleeps at 42/11 s, inside the run's 9 s deadline.",
            DefaultDuration = _ => ConvexDuration,
            World = _ => (Enumerable.Repeat(ConvexGround, 256 * 256).ToArray(), 20f),
            Setup = run =>
            {
                if (run.Mesher == null)
                    throw new InvalidOperationException("the harness scene has no mesher");
                if (run.PhysicsScene is not JoltScene scene)
                    throw new InvalidOperationException("convex scene was not Jolt");
                heartbeat = (float)run.Dt;
                object gravity = Member(scene, "DefaultGravity");
                gravityZ = Component(gravity, "Z");
                ground = run.GroundAt(start.X, start.Y);
                start = new Vector3(start.X, start.Y, ground + 1f + size.Z * 0.5f);
                // The real OpenSim delivery boundary: SceneObjectPart.AddToPhysics
                // calls the nine-argument AddPrimShape with the part's phantom
                // flag and PRIM_PHYSICS_SHAPE_TYPE (JoltScene.cs 1145-1183),
                // and the simulator's new-prim values follow (AsSimulatorAdds).
                actor = run.AsSimulatorAdds(run.PhysicsScene.AddPrimShape(
                    "harness part", pbs, start, size, Quaternion.Identity,
                    true, false, (byte)PhysShapeType.convex, ConvexLocal));
                if (actor == null)
                    throw new InvalidOperationException("the convex part has no actor");
                run.Actor = actor;
                run.ActorSize = size;
                // The cook facts, read off the live part: the kind and the hull
                // count `CookMeshShapeCore` recorded, the mass `GetBodyMass`
                // answers, the hull's volume through the backend's table and
                // the mesher's vertex count for these parameters.
                kind = (string)Member(actor, "ShapeKind");
                hulls = (int)Member(actor, "HullCount");
                mass = actor.Mass;
                object backend = Member(scene, "_backend");
                object shapeId = Member(actor, "ShapeHandle");
                MethodInfo volumeMethod = backend.GetType().GetMethod("GetShapeVolume", Inst)
                    ?? throw new InvalidOperationException("GetShapeVolume is missing");
                volume = (float)(volumeMethod.Invoke(backend, new object[] { shapeId })
                    ?? throw new InvalidOperationException("GetShapeVolume returned nothing"));
                IMesh mesh = run.Mesher.CreateMesh("jolt-prim", pbs, size, 32f, false, false, false)
                    ?? throw new InvalidOperationException("the mesher returned nothing for the cut box");
                float[] vertices = mesh.getVertexListAsFloat()
                    ?? throw new InvalidOperationException("the mesher mesh has no vertices");
                points = vertices.Length / 3;
            },
            Input = run =>
            {
                if (actor == null)
                    return;
                if ((bool)Member(actor, "BodyAwake"))
                    wasAwake = true;
                if (wasAwake && double.IsNaN(sleptAt) && (bool)Member(actor, "PhysicalAndAsleep"))
                {
                    // WatchSleep's reading (ContactScenarios.cs 36-50): the
                    // Input of frame k sees the state the harness sampled as
                    // result.Samples[k-1], so the sleep sample is one behind.
                    sleptAt = run.Now;
                    sleepPos = actor.Position;
                    sleepVel = actor.Velocity;
                    sleepAng = actor.RotationalVelocity;
                }
            },
        };
        var options = new HarnessOptions { RateHz = 11.0, PhysicsRateHz = 0.0, Duration = ConvexDuration };
        RunResult result = Harness.Run(scenario, options);
        if (result.PhysicsRateHz != 0)
            throw new InvalidOperationException("convex physics rate was " + result.PhysicsRateHz.ToString("R", CultureInfo.InvariantCulture));
        if (result.Samples.Count != ConvexBeats)
            throw new InvalidOperationException("convex ran " + result.Samples.Count.ToString(CultureInfo.InvariantCulture) + " heartbeats, not " + ConvexBeats.ToString(CultureInfo.InvariantCulture));
        if (double.IsNaN(sleptAt))
            throw new InvalidOperationException("the convex hull never slept");
        if (!(sleptAt <= ConvexDuration - ConvexMarginSeconds))
            throw new InvalidOperationException("the hull slept at " + sleptAt.ToString("R", CultureInfo.InvariantCulture)
                + " s, which is not a second before the end");
        if (kind != "hull(mesher)")
            throw new InvalidOperationException("the convex part cooked as " + kind);
        if (hulls != 1)
            throw new InvalidOperationException("the convex part holds " + hulls.ToString(CultureInfo.InvariantCulture) + " hulls");
        if (points < 4)
            throw new InvalidOperationException("the mesher gave " + points.ToString(CultureInfo.InvariantCulture) + " points");
        if (!float.IsFinite(volume) || volume <= 0f)
            throw new InvalidOperationException("the hull volume was " + F(volume));
        if (!float.IsFinite(mass) || mass <= 0f)
            throw new InvalidOperationException("the hull mass was " + F(mass));
        for (int i = 0; i < result.Samples.Count; i++)
        {
            if (Math.Abs(result.Samples[i].T - sleptAt) <= 1e-9)
            {
                sleepSample = i;
                break;
            }
        }
        if (sleepSample < 0)
            throw new InvalidOperationException("no sample at the sleep time");
        if (result.Samples[sleepSample].Active != 0)
            throw new InvalidOperationException("the scene still had an awake body on the sleep sample");
        if (sleepSample == 0)
            throw new InvalidOperationException("the hull slept on its first sample");
        if (result.Samples[0].Active == 0)
            throw new InvalidOperationException("the hull was asleep before it was ever woken");
        if (actor == null)
            throw new InvalidOperationException("the convex part vanished");
        Vector3 end = actor.Position;

        var text = new StringBuilder();
        text.Append(FormatLine).Append('\n');
        text.Append("channel harness\n");
        text.Append("scenario convex\n");
        text.Append("baseline ").Append(Baseline).Append('\n');
        text.Append("source_dispatch JoltScene.cs 1145-1183 1282-1310 1546-1712\n");
        text.Append("source_convex JoltPrim.cs 247-262 2240-2255\n");
        text.Append("source_cook JoltPhysicsBackend.cs 1743-1756\n");
        text.Append("source_mass JoltPhysicsBackend.cs 2192-2199\n");
        text.Append("source_rest RestingContactAndBounceTests.cs 93-112\n");
        text.Append("source_rings Meshmerizer.cs 786-814\n");
        text.Append("rate_hz 11\n");
        text.Append("physics_rate_hz 0\n");
        text.Append("warmup 1\n");
        text.Append("heartbeat ").Append(F(heartbeat)).Append('\n');
        text.Append("gravity_z ").Append(F(gravityZ)).Append('\n');
        text.Append("beats ").Append(ConvexBeats.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("duration_s ").Append(F(ConvexDuration)).Append('\n');
        text.Append("deadline_s ").Append(F(ConvexDuration - ConvexMarginSeconds)).Append('\n');
        text.Append("margin_s ").Append(F(ConvexMarginSeconds)).Append('\n');
        text.Append("terrain ").Append(F(ConvexGround)).Append('\n');
        text.Append("ground_z ").Append(F(ground)).Append('\n');
        text.Append("case hull\n");
        text.Append("local ").Append(ConvexLocal.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("profile_curve ").Append(pbs.ProfileCurve.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("profile_begin ").Append(pbs.ProfileBegin.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("profile_end ").Append(pbs.ProfileEnd.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("path_begin ").Append(pbs.PathBegin.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("path_end ").Append(pbs.PathEnd.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("path_curve ").Append(pbs.PathCurve.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("hollow ").Append(pbs.ProfileHollow.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("path_scale_x ").Append(pbs.PathScaleX.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("path_scale_y ").Append(pbs.PathScaleY.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("path_shear_x ").Append(pbs.PathShearX.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("path_shear_y ").Append(pbs.PathShearY.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("path_twist ").Append(pbs.PathTwist.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("path_twist_begin ").Append(pbs.PathTwistBegin.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("path_taper_x ").Append(pbs.PathTaperX.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("path_taper_y ").Append(pbs.PathTaperY.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("path_skew ").Append(pbs.PathSkew.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("path_radius_offset ").Append(pbs.PathRadiusOffset.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("path_revolutions ").Append(pbs.PathRevolutions.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("lod 32\n");
        text.Append("size ").Append(F(size.X)).Append(' ').Append(F(size.Y)).Append(' ').Append(F(size.Z)).Append('\n');
        text.Append("pos ").Append(F(start.X)).Append(' ').Append(F(start.Y)).Append(' ').Append(F(start.Z)).Append('\n');
        text.Append("rotation 00000000 00000000 00000000 3F800000\n");
        text.Append("kind ").Append(kind).Append('\n');
        text.Append("hulls ").Append(hulls.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("points ").Append(points.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("volume ").Append(F(volume)).Append('\n');
        text.Append("density 447A0000\n");
        text.Append("gravity_modifier 3F800000\n");
        text.Append("buoyancy 00000000\n");
        text.Append("friction 3F19999A\n");
        text.Append("restitution 3F000000\n");
        text.Append("mass ").Append(F(mass)).Append('\n');
        text.Append("mass_nonzero 1\n");
        text.Append("case rest\n");
        text.Append("rest_z ").Append(F(ground + size.Z * 0.5f)).Append('\n');
        text.Append("sleep_index ").Append((sleepSample + 1).ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("sleep_sample ").Append(sleepSample.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("sleep_t ").Append(D(sleptAt)).Append('\n');
        text.Append("asleep_before_deadline 1\n");
        text.Append("sleep_pos ").Append(F(sleepPos.X)).Append(' ').Append(F(sleepPos.Y)).Append(' ').Append(F(sleepPos.Z)).Append('\n');
        text.Append("sleep_vel ").Append(F(sleepVel.X)).Append(' ').Append(F(sleepVel.Y)).Append(' ').Append(F(sleepVel.Z)).Append('\n');
        text.Append("sleep_ang ").Append(F(sleepAng.X)).Append(' ').Append(F(sleepAng.Y)).Append(' ').Append(F(sleepAng.Z)).Append('\n');
        text.Append("end_pos ").Append(F(end.X)).Append(' ').Append(F(end.Y)).Append(' ').Append(F(end.Z)).Append('\n');
        return text.ToString();
    }
}
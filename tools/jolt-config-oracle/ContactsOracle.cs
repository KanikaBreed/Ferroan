// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// Q392 (P3.3f): the native backend's contact reports. Each case drives one
// JoltPhysicsBackend directly - Initialize, the platform box, the scenario
// box, ActivateBody, then Step heartbeats - so the drained ContactReports are
// exactly what PushContact built: OnContactAdded and OnContactPersisted
// (JoltPhysicsBackend.cs 1043-1044) and the report at 1641-1679 (the point on
// body 1 at manifold index 0, the normal, the relative speed and the impulse
// estimate), behind the Persist gate and the listening switch at 1633-1639.
// The End phase is not this row: the ring holds it, and this recording counts
// only the Begin and Persist reports, as the Rust scene collects only those.
//
// The settings are the shipped [Jolt] values the Rust region scene carries:
// gravity -9.80665, 6 collision steps, 20 velocity and 2 position iterations,
// the 65536/65536/16384 caps, and the wood box the harness gives a simulator
// prim (friction 0.6, restitution 0.5, damping 0.02/0.05, density 1000 scaled
// by 0.01, WhenFast CCD, created asleep and activated before the first step).
// The cases:
//   drop   - a 1 m box 4 m over a static 3 x 3 m platform, watching events:
//            the estimator runs, so a fast impact reports its impulse, and
//            every touching step after the first reports a Persist.
//   quiet  - the same drop with no watcher: Begin still reports, with no
//            estimate, and the Persist gate forwards nothing.
//   tilted - the same box tipped 30 degrees about X and spinning about Z, so
//            the contact is an edge, the two bodies' contact points differ,
//            and the point velocities differ from the centre velocities.
//   terrain - Q186 (P3.66): the engine drop against terrain. The same wood
//            box from the harness drop's own start (Course.Ground + 5 + 0.5),
//            let fall onto the cooked heightfield the region scene builds: a
//            flat 257-square field at 25 m at 1 m spacing - the pad
//            JoltScene.SetTerrain (3552-3586) feeds CreateHeightFieldShape,
//            placed by the backend's SetTerrain (4542-4602) as a static
//            Terrain-layer body at the origin with the settings' terrain
//            friction and restitution. The terrain is created before the box,
//            so it takes the first handle and the box the second, as the Rust
//            scene's set_height_map then add_scenario_box do.
// The inputs and every report field are recorded as float bits; two reads must
// match, and the native is the deterministic linux-x64 anchor or the run
// skips.

using System.Globalization;
using System.Numerics;
using System.Text;
using OpenSim.Region.PhysicsModules.Jolt.Backend;

namespace Ferroan.JoltConfigOracle;

static partial class RecordOracle
{
    const int ContactsBeats = 40;
    const float ContactsHeartbeat = 1f / 11f;

    // Q186 (P3.66): the terrain case's heightfield. A 256 m region pads to a
    // 257-square field by edge replication (JoltScene.cs 3568-3580); a flat
    // field at the harness course ground (Harness.cs 388, 401-412) pads to
    // itself. The 1 m spacing and the unit height scale are the engine's own
    // (JoltScene.cs 3584-3586), and the backend places the cooked shape at
    // the origin (JoltPhysicsBackend.cs 4542-4602).
    const int TerrainSamples = 257;
    const float TerrainHeight = 25f;
    const float TerrainSpacing = 1f;

    internal static string SceneContactsText()
    {
        string first = CaptureSceneContacts();
        string second = CaptureSceneContacts();
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("scene contacts differed between two reads");
        return first;
    }

    static string CaptureSceneContacts()
    {
        NativeIdentity native = RequireAnchor();
        var text = new StringBuilder();
        text.Append("format 1\n");
        text.Append("channel backend\n");
        text.Append("scenario scene-contacts\n");
        text.Append("baseline ").Append(Baseline).Append('\n');
        text.Append("source JoltPhysicsBackend.cs 1043-1044\n");
        text.Append("source_report JoltPhysicsBackend.cs 1641-1679\n");
        text.Append("source_gate JoltPhysicsBackend.cs 1633-1639\n");
        text.Append("source_listener JoltPhysicsBackend.cs 5331-5377\n");
        text.Append("native_file ").Append(native.File).Append('\n');
        text.Append("native_size ").Append(native.Bytes.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("native_sha256 ").Append(native.Sha256).Append('\n');
        text.Append("native_rid ").Append(native.Rid).Append('\n');
        text.Append("native_origin ").Append(native.Origin).Append('\n');
        text.Append("heartbeat ").Append(F(ContactsHeartbeat)).Append('\n');
        text.Append("collision_steps 6\n");
        text.Append("gravity_z C11CE80A\n");
        text.Append("velocity_iterations 20\n");
        text.Append("position_iterations 2\n");
        text.Append("speculative_contact ").Append(F(0.02f)).Append('\n');
        text.Append("sleep_velocity ").Append(F(0.03f)).Append('\n');
        text.Append("min_velocity_for_restitution ").Append(F(1.0f)).Append('\n');
        // The platform every case shares: the static wood box the rest-platform
        // scenario rests on, 3 x 3 x 0.5 m with its top at 28 m.
        text.Append("platform_half ").Append(F(1.5f)).Append(' ').Append(F(1.5f)).Append(' ').Append(F(0.25f)).Append('\n');
        text.Append("platform_pos ").Append(F(128f)).Append(' ').Append(F(128f)).Append(' ').Append(F(27.75f)).Append('\n');
        AppendContactsCase(text, "drop", true, new Vector3(128f, 128f, 32.5f), Quaternion.Identity, Vector3.Zero, Vector3.Zero);
        AppendContactsCase(text, "quiet", false, new Vector3(128f, 128f, 32.5f), Quaternion.Identity, Vector3.Zero, Vector3.Zero);
        float tilt = 30f * MathF.PI / 180f;
        AppendContactsCase(
            text,
            "tilted",
            true,
            new Vector3(128f, 128f, 29.5f),
            new Quaternion(MathF.Sin(tilt * 0.5f), 0f, 0f, MathF.Cos(tilt * 0.5f)),
            Vector3.Zero,
            new Vector3(0f, 0f, 2f));
        AppendTerrainCase(text);
        ConfirmLoaded(native);
        return text.ToString().Replace("\r\n", "\n");
    }

    static void AppendContactsCase(
        StringBuilder text,
        string name,
        bool wants,
        Vector3 position,
        Quaternion rotation,
        Vector3 linear,
        Vector3 angular)
    {
        var settings = PhysicsBackendSettings.Default;
        settings.VelocityIterations = 20;
        settings.CollisionSteps = 6;
        // The two solver distances the Rust scene pins as constants; the
        // engine's own defaults are these values, and the fixture names them
        // so a change on either side fails the comparison.
        settings.SpeculativeContactDistance = 0.02f;
        settings.SleepVelocityThreshold = 0.03f;
        var backend = new JoltPhysicsBackend();
        try
        {
            backend.Initialize(settings);
            ShapeId platformShape = backend.CreateBoxShape(new Vector3(1.5f, 1.5f, 0.25f));
            BodyDesc platformDesc = BodyDesc.Default;
            platformDesc.Shape = platformShape;
            platformDesc.Position = new Vector3(128f, 128f, 27.75f);
            platformDesc.Friction = 0.6f;
            platformDesc.Restitution = 0.5f;
            BodyId platform = backend.CreateBody(platformDesc);
            if (!platform.IsValid)
                throw new InvalidOperationException(name + " platform was refused");

            ShapeId boxShape = backend.CreateBoxShape(new Vector3(0.5f, 0.5f, 0.5f));
            BodyDesc boxDesc = BodyDesc.Default;
            boxDesc.Shape = boxShape;
            boxDesc.Position = position;
            boxDesc.Orientation = rotation;
            boxDesc.LinearVelocity = linear;
            boxDesc.AngularVelocity = angular;
            boxDesc.MotionType = BodyMotionType.Dynamic;
            boxDesc.Layer = PhysicsLayer.Dynamic;
            boxDesc.Friction = 0.6f;
            boxDesc.Restitution = 0.5f;
            boxDesc.LinearDamping = 0.02f;
            boxDesc.AngularDamping = 0.05f;
            boxDesc.GravityFactor = 1f;
            boxDesc.Mass = 0f;
            boxDesc.Density = 10f;
            boxDesc.Ccd = ContinuousCollision.WhenFast;
            boxDesc.StartActive = false;
            boxDesc.WantsContactEvents = wants;
            BodyId box = backend.CreateBody(boxDesc);
            if (!box.IsValid)
                throw new InvalidOperationException(name + " box was refused");

            // The pending-activation drain at the top of the next Simulate:
            // the box wakes before the first step, never on insert.
            backend.ActivateBody(box);

            text.Append("case ").Append(name).Append('\n');
            text.Append("wants ").Append(wants ? "1" : "0").Append('\n');
            text.Append("box_half ").Append(F(0.5f)).Append(' ').Append(F(0.5f)).Append(' ').Append(F(0.5f)).Append('\n');
            text.Append("box_pos ").Append(F(position.X)).Append(' ').Append(F(position.Y)).Append(' ').Append(F(position.Z)).Append('\n');
            text.Append("box_rot ").Append(F(rotation.X)).Append(' ').Append(F(rotation.Y)).Append(' ').Append(F(rotation.Z)).Append(' ').Append(F(rotation.W)).Append('\n');
            text.Append("box_lin ").Append(F(linear.X)).Append(' ').Append(F(linear.Y)).Append(' ').Append(F(linear.Z)).Append('\n');
            text.Append("box_ang ").Append(F(angular.X)).Append(' ').Append(F(angular.Y)).Append(' ').Append(F(angular.Z)).Append('\n');
            text.Append("beats ").Append(ContactsBeats.ToString(CultureInfo.InvariantCulture)).Append('\n');

            var bodyBuf = new BodyState[64];
            var charBuf = new CharacterState[8];
            var contactBuf = new ContactReport[64];
            var lines = new List<string>();
            for (int beat = 0; beat < ContactsBeats; beat++)
            {
                StepResult result = backend.Step(ContactsHeartbeat, bodyBuf, charBuf, contactBuf);
                if (result.BodyBufferOverflowed || result.ContactBufferOverflowed)
                    throw new InvalidOperationException(name + " beat " + beat.ToString(CultureInfo.InvariantCulture) + " overflowed a buffer");
                lines.Clear();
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
                }
                text.Append("beat ").Append(beat.ToString(CultureInfo.InvariantCulture))
                    .Append(" n ").Append(kept.ToString(CultureInfo.InvariantCulture)).Append('\n');
                foreach (string line in lines)
                    text.Append(line).Append('\n');
            }
        }
        finally
        {
            backend.Dispose();
        }
    }

    // Q186 (P3.66): the engine drop against terrain, the fourth case. The
    // support is the cooked heightfield instead of the platform box; the box,
    // the gates and the report line are the drop case's, so this method
    // mirrors AppendContactsCase's report formatting field for field.
    static void AppendTerrainCase(StringBuilder text)
    {
        var settings = PhysicsBackendSettings.Default;
        settings.VelocityIterations = 20;
        settings.CollisionSteps = 6;
        // The two solver distances the Rust scene pins as constants, set the
        // way the platform cases set them.
        settings.SpeculativeContactDistance = 0.02f;
        settings.SleepVelocityThreshold = 0.03f;
        var backend = new JoltPhysicsBackend();
        try
        {
            backend.Initialize(settings);

            // The flat field the region scene's SetTerrain cooks: 257 samples
            // per side at 1 m spacing, every sample at the course ground. The
            // engine pads and feeds it the same way (JoltScene.cs 3568-3586).
            float[] field = new float[TerrainSamples * TerrainSamples];
            Array.Fill(field, TerrainHeight);
            ShapeId terrain = backend.CreateHeightFieldShape(
                field,
                TerrainSamples,
                TerrainSamples,
                new Vector3(TerrainSpacing, TerrainSpacing, TerrainSpacing));
            backend.SetTerrain(terrain, Vector3.Zero);

            Vector3 position = new Vector3(128f, 128f, 30.5f);
            Quaternion rotation = Quaternion.Identity;
            Vector3 linear = Vector3.Zero;
            Vector3 angular = Vector3.Zero;
            ShapeId boxShape = backend.CreateBoxShape(new Vector3(0.5f, 0.5f, 0.5f));
            BodyDesc boxDesc = BodyDesc.Default;
            boxDesc.Shape = boxShape;
            boxDesc.Position = position;
            boxDesc.Orientation = rotation;
            boxDesc.LinearVelocity = linear;
            boxDesc.AngularVelocity = angular;
            boxDesc.MotionType = BodyMotionType.Dynamic;
            boxDesc.Layer = PhysicsLayer.Dynamic;
            boxDesc.Friction = 0.6f;
            boxDesc.Restitution = 0.5f;
            boxDesc.LinearDamping = 0.02f;
            boxDesc.AngularDamping = 0.05f;
            boxDesc.GravityFactor = 1f;
            boxDesc.Mass = 0f;
            boxDesc.Density = 10f;
            boxDesc.Ccd = ContinuousCollision.WhenFast;
            boxDesc.StartActive = false;
            boxDesc.WantsContactEvents = true;
            BodyId box = backend.CreateBody(boxDesc);
            if (!box.IsValid)
                throw new InvalidOperationException("terrain box was refused");

            // The pending-activation drain at the top of the next Simulate:
            // the box wakes before the first step, never on insert.
            backend.ActivateBody(box);

            text.Append("case terrain\n");
            text.Append("wants 1\n");
            text.Append("terrain_samples ").Append(TerrainSamples.ToString(CultureInfo.InvariantCulture)).Append('\n');
            text.Append("terrain_field ").Append(F(TerrainHeight)).Append('\n');
            text.Append("terrain_scale ").Append(F(TerrainSpacing)).Append(' ').Append(F(TerrainSpacing)).Append(' ').Append(F(TerrainSpacing)).Append('\n');
            text.Append("terrain_pos ").Append(F(0f)).Append(' ').Append(F(0f)).Append(' ').Append(F(0f)).Append('\n');
            text.Append("box_half ").Append(F(0.5f)).Append(' ').Append(F(0.5f)).Append(' ').Append(F(0.5f)).Append('\n');
            text.Append("box_pos ").Append(F(position.X)).Append(' ').Append(F(position.Y)).Append(' ').Append(F(position.Z)).Append('\n');
            text.Append("box_rot ").Append(F(rotation.X)).Append(' ').Append(F(rotation.Y)).Append(' ').Append(F(rotation.Z)).Append(' ').Append(F(rotation.W)).Append('\n');
            text.Append("box_lin ").Append(F(linear.X)).Append(' ').Append(F(linear.Y)).Append(' ').Append(F(linear.Z)).Append('\n');
            text.Append("box_ang ").Append(F(angular.X)).Append(' ').Append(F(angular.Y)).Append(' ').Append(F(angular.Z)).Append('\n');
            text.Append("beats ").Append(ContactsBeats.ToString(CultureInfo.InvariantCulture)).Append('\n');

            var bodyBuf = new BodyState[64];
            var charBuf = new CharacterState[8];
            var contactBuf = new ContactReport[64];
            var lines = new List<string>();
            for (int beat = 0; beat < ContactsBeats; beat++)
            {
                StepResult result = backend.Step(ContactsHeartbeat, bodyBuf, charBuf, contactBuf);
                if (result.BodyBufferOverflowed || result.ContactBufferOverflowed)
                    throw new InvalidOperationException("terrain beat " + beat.ToString(CultureInfo.InvariantCulture) + " overflowed a buffer");
                lines.Clear();
                int kept = 0;
                for (int i = 0; i < result.ContactCount; i++)
                {
                    ContactReport report = contactBuf[i];
                    if (report.Phase == ContactPhase.End)
                        continue;   // not this row; the dispatch rows carry it
                    if (report.Phase != ContactPhase.Begin && report.Phase != ContactPhase.Persist)
                        throw new InvalidOperationException("terrain reported an unknown phase");
                    if (kept >= contactBuf.Length)
                        throw new InvalidOperationException("terrain beat " + beat.ToString(CultureInfo.InvariantCulture) + " filled the report buffer");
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
                }
                text.Append("beat ").Append(beat.ToString(CultureInfo.InvariantCulture))
                    .Append(" n ").Append(kept.ToString(CultureInfo.InvariantCulture)).Append('\n');
                foreach (string line in lines)
                    text.Append(line).Append('\n');
            }
        }
        finally
        {
            backend.Dispose();
        }
    }
}
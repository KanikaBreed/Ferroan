// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// The inertia recording of P3.86 (Q573). Two dynamic one-metre boxes fall from
// the same height. One receives `PhysicsActor.SetInertiaData` with an override
// its own body data does not match; the other receives nothing. The Jolt module
// overrides neither inertia virtual: `PhysicsActor.cs` 631-645 (the base get
// and the empty set) stands, and `OpenSim.Region.PhysicsModules.Jolt*` holds no
// `SetInertiaData` or `GetInertiaData`. The recording requires what the pin
// shows, so the stored override never reaches the body: `JoltPrim.Mass`
// (`JoltPrim.cs` 1228-1236) reads the same creation mass on both bodies at
// every beat, the free-flight position and velocity of the two match, one
// rotational impulse applied to both at beat 1 (the push path of
// `AddAngularForce`, `JoltPrim.cs` 2199-2209, applied as it comes) turns both
// bodies by the same angular velocity from beat 2, and `GetInertiaData` on
// both returns the actor's base data at beats 0 and 9: the mass, the centre of
// mass minus the position, zero inertia and zero aux. The override values and
// the impulse are recorded as inputs beside the trace. Line numbers are the
// Pin9 checkout this recorder builds (D157); the row cites the same methods at
// Pin10.

using System.Globalization;
using System.Text;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Region.PhysicsModules.Jolt.Harness;
using OpenSim.Region.PhysicsModules.SharedBase;

namespace Ferroan.JoltConfigOracle;

static partial class RecordOracle
{
    // 10f/11f divided by the 1/11 heartbeat is a hair over 10, so the harness
    // runs 11 frames and beat 9 is read on the input before frame 10, as in
    // the body-flags scenario.
    const float InertiaDuration = 10f / 11f;
    const uint InertiaOverrideLocal = 5121;
    const uint InertiaControlLocal = 5122;
    const int InertiaLastBeat = 9;
    static readonly Vector3 InertiaTorque = new(0f, 2.5f, 0f);

    static string InertiaText()
    {
        string first = CaptureInertia();
        string second = CaptureInertia();
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("inertia recording differed between two reads");
        return first;
    }

    static string CaptureInertia()
    {
        var snaps = new List<string>();
        var gets = new List<string>();
        PhysicsActor overridden = null;
        PhysicsActor control = null;
        float createdMass = float.NaN;
        float gravityX = float.NaN, gravityY = float.NaN, gravityZ = float.NaN;
        float linearDamping = float.NaN, heartbeat = float.NaN;
        int collisionSteps = -1;

        // The override the scene would store on the root part. It matches
        // nothing about the body: 500 kg against the 10 kg box, an offset
        // centre of mass, a different tensor and a non-identity aux.
        var data = new PhysicsInertiaData
        {
            TotalMass = 500f,
            CenterOfMass = new Vector3(0.25f, 0.5f, 0.75f),
            Inertia = new Vector3(2f, 3f, 4f),
            InertiaRotation = new Vector4(0.1f, 0.2f, 0.3f, 0.9f),
        };

        void Snapshot(int beat)
        {
            foreach ((string name, PhysicsActor actor) in new[] { ("override", overridden), ("control", control) })
            {
                snaps.Add(string.Join(' ',
                    "state", name, "beat", beat.ToString(CultureInfo.InvariantCulture),
                    "local", (name == "override" ? InertiaOverrideLocal : InertiaControlLocal).ToString(CultureInfo.InvariantCulture),
                    "mass", F(actor.Mass),
                    "pos", F(actor.Position.X), F(actor.Position.Y), F(actor.Position.Z),
                    "vel", F(actor.Velocity.X), F(actor.Velocity.Y), F(actor.Velocity.Z),
                    "avel", F(actor.RotationalVelocity.X), F(actor.RotationalVelocity.Y), F(actor.RotationalVelocity.Z)));
                if (beat != 0 && beat != InertiaLastBeat)
                    continue;
                PhysicsInertiaData inertia = actor.GetInertiaData();
                gets.Add(string.Join(' ',
                    "inertia-get", name, "beat", beat.ToString(CultureInfo.InvariantCulture),
                    "mass", F(inertia.TotalMass),
                    "com", F(inertia.CenterOfMass.X), F(inertia.CenterOfMass.Y), F(inertia.CenterOfMass.Z),
                    "inertia", F(inertia.Inertia.X), F(inertia.Inertia.Y), F(inertia.Inertia.Z),
                    "aux", F(inertia.InertiaRotation.X), F(inertia.InertiaRotation.Y), F(inertia.InertiaRotation.Z), F(inertia.InertiaRotation.W)));
            }
        }

        var scenario = new Scenario
        {
            Name = "inertia",
            Description = "The stored inertia override never reaches the Jolt body: mass, free flight, one rotational impulse and the actor's base get are the same with and without it.",
            DefaultDuration = _ => InertiaDuration,
            Setup = run =>
            {
                object scene = run.PhysicsScene;
                object gravity = Member(scene, "DefaultGravity");
                gravityX = Component(gravity, "X");
                gravityY = Component(gravity, "Y");
                gravityZ = Component(gravity, "Z");
                linearDamping = (float)Member(scene, "PrimLinearDamping");
                collisionSteps = (int)Member(scene, "CollisionSteps");
                heartbeat = (float)run.Dt;
                if (collisionSteps < 1 || !float.IsFinite(gravityZ) || !float.IsFinite(linearDamping) || heartbeat <= 0f)
                    throw new InvalidOperationException("inertia is missing gravity, damping or the solver step");
                PrimitiveBaseShape box = PrimitiveBaseShape.CreateBox();
                overridden = run.AddPart(box, new Vector3(1f, 1f, 1f), new Vector3(40f, 40f, 30.5f), Quaternion.Identity, true, InertiaOverrideLocal);
                control = run.AddPart(box, new Vector3(1f, 1f, 1f), new Vector3(80f, 40f, 30.5f), Quaternion.Identity, true, InertiaControlLocal);
                createdMass = overridden.Mass;
                if (!float.IsFinite(createdMass) || createdMass <= 0f)
                    throw new InvalidOperationException("inertia box mass was " + createdMass.ToString("R", CultureInfo.InvariantCulture));
                // `SceneObjectGroup.SetInertiaData` forwards to the actor; the
                // Jolt module does not override it, so the base empty virtual
                // stands and the body keeps its own data.
                overridden.SetInertiaData(data);
                run.Actor = overridden;
                run.ActorSize = new Vector3(1f, 1f, 1f);
                Snapshot(0);
            },
            Input = run =>
            {
                int beat = run.Heartbeats;
                if (beat == 1)
                {
                    // The same rotational impulse on both bodies, applied as
                    // it comes (the push path), before this frame's step.
                    overridden.AddAngularForce(InertiaTorque, true);
                    control.AddAngularForce(InertiaTorque, true);
                }
                if (beat == 1 || beat == 2 || beat == InertiaLastBeat)
                    Snapshot(beat);
            },
        };
        var options = new HarnessOptions
        {
            PhysicsRateHz = 0,
            Duration = InertiaDuration,
            WarmUpStep = false,
        };
        RunResult result = Harness.Run(scenario, options);
        if (result.PhysicsRateHz != 0)
            throw new InvalidOperationException("inertia physics rate was " + result.PhysicsRateHz.ToString("R", CultureInfo.InvariantCulture));
        if (result.Samples.Count != 11)
            throw new InvalidOperationException("inertia samples were " + result.Samples.Count.ToString(CultureInfo.InvariantCulture));
        RequireInertiaFacts(snaps, gets, createdMass, data);

        var text = new StringBuilder();
        text.Append("format 1\n");
        text.Append("channel harness\n");
        text.Append("scenario inertia\n");
        text.Append("baseline ").Append(Baseline).Append('\n');
        text.Append("source_actor PhysicsActor.cs 631-645\n");
        text.Append("source_mass JoltPrim.cs 1228-1236\n");
        text.Append("source_com JoltPrim.cs 1453-1500\n");
        text.Append("source_torque JoltPrim.cs 2199-2209\n");
        text.Append("rate_hz 11\n");
        text.Append("physics_rate_hz 0\n");
        text.Append("samples ").Append(result.Samples.Count.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("beats 0 1 2 9\n");
        text.Append("collision_steps ").Append(collisionSteps.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("gravity ").Append(F(gravityX)).Append(' ').Append(F(gravityY)).Append(' ').Append(F(gravityZ)).Append('\n');
        text.Append("linear_damping ").Append(F(linearDamping)).Append('\n');
        text.Append("heartbeat ").Append(F(heartbeat)).Append('\n');
        text.Append("created_mass ").Append(F(createdMass)).Append('\n');
        text.Append("override mass ").Append(F(data.TotalMass))
            .Append(" center ").Append(F(data.CenterOfMass.X)).Append(' ').Append(F(data.CenterOfMass.Y)).Append(' ').Append(F(data.CenterOfMass.Z))
            .Append(" inertia ").Append(F(data.Inertia.X)).Append(' ').Append(F(data.Inertia.Y)).Append(' ').Append(F(data.Inertia.Z))
            .Append(" rot ").Append(F(data.InertiaRotation.X)).Append(' ').Append(F(data.InertiaRotation.Y)).Append(' ').Append(F(data.InertiaRotation.Z)).Append(' ').Append(F(data.InertiaRotation.W)).Append('\n');
        text.Append("torque beat 1 vec ").Append(F(InertiaTorque.X)).Append(' ').Append(F(InertiaTorque.Y)).Append(' ').Append(F(InertiaTorque.Z)).Append('\n');
        text.Append("reads 2\n");
        text.Append('\n');
        foreach (string snap in snaps)
            text.Append(snap).Append('\n');
        foreach (string line in gets)
            text.Append(line).Append('\n');
        return text.ToString();
    }

    /// <summary>
    /// The facts the row closes on, required before the bytes are recorded: the
    /// override never reaches the body. A module that applied the stored mass,
    /// tensor or centre of mass, or an actor get that returned the stored
    /// override, fails here instead of recording different bytes.
    /// </summary>
    static void RequireInertiaFacts(List<string> snaps, List<string> gets, float createdMass, PhysicsInertiaData data)
    {
        if (snaps.Count != 8 || gets.Count != 4)
            throw new InvalidOperationException("inertia recorded " + snaps.Count + " states and " + gets.Count + " gets");
        foreach (string snap in snaps)
        {
            string[] words = snap.Split(' ', StringSplitOptions.RemoveEmptyEntries);
            // state <name> beat <n> local <id> mass <hex> pos <3> vel <3> avel <3>
            if (words.Length != 20)
                throw new InvalidOperationException("inertia state had " + words.Length + " words");
            string name = words[1];
            int beat = int.Parse(words[3], CultureInfo.InvariantCulture);
            float mass = UnpackF(words[7]);
            if (mass != createdMass)
                throw new InvalidOperationException("the " + name + " body mass moved to " + mass.ToString("R", CultureInfo.InvariantCulture) + " under the override");
            float wx = UnpackF(words[17]), wy = UnpackF(words[18]), wz = UnpackF(words[19]);
            if (beat <= 1 && (wx != 0f || wy != 0f || wz != 0f))
                throw new InvalidOperationException(name + " beat " + beat + " turned before the impulse was consumed");
            if (beat >= 2 && MathF.Abs(wy) <= 0.001f)
                throw new InvalidOperationException(name + " beat " + beat + " did not turn after the impulse");
        }
        // The two bodies answered the same impulse the same way: every beat's
        // velocity and angular velocity match bit for bit, the heights match,
        // and the X positions differ by the 40 m of separation.
        for (int i = 0; i + 1 < snaps.Count; i += 2)
        {
            string[] left = snaps[i].Split(' ', StringSplitOptions.RemoveEmptyEntries);
            string[] right = snaps[i + 1].Split(' ', StringSplitOptions.RemoveEmptyEntries);
            for (int word = 13; word <= 19; word++)
            {
                if (left[word] != right[word])
                    throw new InvalidOperationException("the override body and the control differ at beat " + left[3] + " word " + word);
            }
            if (left[10] != right[10] || left[11] != right[11])
                throw new InvalidOperationException("the two bodies differ in Y or Z at beat " + left[3]);
            // The scenario places the two bodies 40 m apart in X; the check
            // takes the separation unsigned, so it reads the same from either
            // side of the subtraction.
            float dx = MathF.Abs(UnpackF(left[9]) - UnpackF(right[9]));
            if (MathF.Abs(dx - 40f) > 0.0001f)
                throw new InvalidOperationException("the two bodies are " + dx.ToString("R", CultureInfo.InvariantCulture) + " m apart in X");
        }
        // The actor's base get on both bodies: the mass, the centre of mass
        // minus the position (zero for a box), zero inertia and zero aux. The
        // stored override appears in none of them, before or after the impulse.
        foreach (string line in gets)
        {
            string[] words = line.Split(' ', StringSplitOptions.RemoveEmptyEntries);
            // inertia-get <name> beat <n> mass <hex> com <3> inertia <3> aux <4>
            if (words.Length != 19)
                throw new InvalidOperationException("inertia-get had " + words.Length + " words");
            float mass = UnpackF(words[5]);
            if (mass != createdMass)
                throw new InvalidOperationException("GetInertiaData mass was " + mass.ToString("R", CultureInfo.InvariantCulture));
            // The centre, the inertia and the aux rotation of the base get,
            // by word: the label words between them are not zeros.
            foreach (int word in new[] { 7, 8, 9, 11, 12, 13, 15, 16, 17, 18 })
            {
                if (words[word] != "00000000")
                    throw new InvalidOperationException("GetInertiaData carried " + words[word] + " besides the mass");
            }
        }
        if (data.TotalMass == createdMass)
            throw new InvalidOperationException("the override mass matched the body mass");
    }

    static float UnpackF(string hex) =>
        BitConverter.Int32BitsToSingle(unchecked((int)uint.Parse(hex, NumberStyles.HexNumber, CultureInfo.InvariantCulture)));
}
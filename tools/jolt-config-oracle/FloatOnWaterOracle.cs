// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// Float on water (P3.88, Q575): the call the pin's Jolt module leaves a
// no-op, measured. `SceneObjectPart.SetFloatOnWater`
// (SceneObjectPart.cs 3791-3797) sends the flag to the part's actor only:
// `pa.FloatOnWater = (floatYN == 1)`. The actor's property is a virtual
// setter that does nothing (PhysicsActor.cs 523 at this pin, 541 at Pin10),
// and the Jolt module overrides neither the prim's nor the character's: only
// the BulletS actors implement it (BSPrim.cs 1113, BSCharacter.cs 630), and
// ubODE's (ODEPrim.cs 3311) is not ported either (D9). That is the reason
// the row is a no-op: the flag is stored nowhere and persisted nowhere.
//
// The recording runs the real compiled `SceneObjectPart.SetFloatOnWater`
// against the harness's own `JoltPrim` actor: a part from the region-restore
// constructor, its `PhysActor` set to the box's actor, and the method called
// before the first step (1), at beat 10 (0, the clear), beat 20 (1, the
// second call), beat 30 (2, a non-one int the pin's `== 1` conversion makes
// false) and beat 45 (1, while the box rests). A control run of the same
// scene never receives a call. The two runs must be bit-identical sample by
// sample — the closing claim, measured in the harness — and the whole
// recording must repeat byte-identically on a second capture.
//
// Two geometries, each with its own water level set through
// `JoltScene.SetWaterLevel` (3691-3695, the P3.2e runtime input) before the
// box's first step: submerged (water at 27 m, above the resting box, so the
// 0.5 m wood box is below the surface for the whole run) and not submerged
// (water at 21.5 m, the P3.2e swap value, below the ground, so the box never
// nears the surface). The box is the rest-ground box (ContactScenarios.cs
// 68-81 and 103-106) with the `AsSimulatorAdds` values, dropped 1 m onto the
// flat 25 m ground and watched to rest; the trace runs 6 s (66 heartbeats at
// 11 Hz), past the sleep. The trace written per case is the control run's;
// `identical 1` is the measured fact that the called run equals it.
//
// The probes pin the "reaches only the no-op setter" facts as runtime
// facts: the actor's runtime type resolves `FloatOnWater` to the
// `PhysicsActor` base virtual (no override anywhere in the Jolt chain), the
// setter has no getter (the flag cannot be read back, so it is not stored
// even on the actor), and `SceneObjectPart` holds no field or property named
// for the flag (there is nothing a store or a persistence path could hold).
// The run counts its executed calls, so a scenario that silently skipped one
// cannot pass. The bare part's `PhysActor` is cleared when its run ends: the
// part's finalizer removes the actor from physics through `ParentGroup`,
// which a probe part does not have, and the clear keeps disposal off that
// path.
// It writes fixtures/jolt-record/float-on-water.txt.
// The pinned checkout is not modified.

using System.Globalization;
using System.Reflection;
using System.Text;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Region.Framework.Scenes;
using OpenSim.Region.PhysicsModules.Jolt;
using OpenSim.Region.PhysicsModules.Jolt.Harness;
using OpenSim.Region.PhysicsModules.SharedBase;

namespace Ferroan.JoltConfigOracle;

static partial class RecordOracle
{
    /// <summary>6 s at 11 Hz: 66 heartbeats, past the box's sleep near beat 42.</summary>
    const float FloatOnWaterDuration = 6f;
    const int FloatOnWaterBeats = 66;

    /// <summary>The submerged geometry's water: above the resting box's top
    /// (25.5 m), so the box is below the surface for the whole run.</summary>
    const float FloatOnWaterSubmerged = 27f;

    /// <summary>The not-submerged geometry's water: the P3.2e swap value,
    /// below the 25 m ground, so the box never nears the surface.</summary>
    const float FloatOnWaterAbove = 21.5f;

    /// <summary>The call schedule the called runs execute after the setup
    /// call. The pin's part method converts with `floatYN == 1`, so the 2 at
    /// beat 30 is a false call.</summary>
    static readonly (int Beat, int Value)[] FloatOnWaterCalls =
    {
        (10, 0),
        (20, 1),
        (30, 2),
        (45, 1),
    };

    static string FloatOnWaterText()
    {
        string first = CaptureFloatOnWater();
        string second = CaptureFloatOnWater();
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("float-on-water recording differed between two reads");
        return first;
    }

    static string CaptureFloatOnWater()
    {
        FloatOnWaterCase submerged = CaptureFloatOnWaterCase(FloatOnWaterSubmerged, "submerged");
        FloatOnWaterCase above = CaptureFloatOnWaterCase(FloatOnWaterAbove, "above");

        // The box facts are shared: both cases drop the same box on the same
        // ground; only the water differs. The probes come from the called
        // runs, which read them.
        FloatOnWaterCase c = submerged;
        var text = new StringBuilder();
        text.Append(FormatLine).Append('\n');
        text.Append("channel harness\n");
        text.Append("scenario float-on-water\n");
        text.Append("baseline ").Append(Baseline).Append('\n');
        text.Append("source_part SceneObjectPart.cs 3791-3797\n");
        text.Append("source_setter PhysicsActor.cs 523\n");
        text.Append("source_lsl LSLSystemAPI.cs 12689-12693\n");
        text.Append("source_water JoltScene.cs 3691-3695\n");
        text.Append("source_water_backend JoltPhysicsBackend.cs 4604-4609\n");
        text.Append("source_not_ported BSPrim.cs 1113 BSCharacter.cs 630 ODEPrim.cs 3311\n");
        text.Append("rate_hz 11\n");
        text.Append("physics_rate_hz 0\n");
        text.Append("warmup 1\n");
        text.Append("reads 2\n");
        text.Append("heartbeat ").Append(F(c.Heartbeat)).Append('\n');
        text.Append("gravity_z ").Append(F(c.GravityZ)).Append('\n');
        text.Append("ground_z ").Append(F(c.Ground)).Append('\n');
        text.Append("duration_s ").Append(F(FloatOnWaterDuration)).Append('\n');
        text.Append("beats ").Append(FloatOnWaterBeats.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("box_local ").Append(c.Local.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("size ").Append(F(c.Size.X)).Append(' ').Append(F(c.Size.Y)).Append(' ').Append(F(c.Size.Z)).Append('\n');
        text.Append("pos ").Append(F(c.Start.X)).Append(' ').Append(F(c.Start.Y)).Append(' ').Append(F(c.Start.Z)).Append('\n');
        text.Append("rotation 00000000 00000000 00000000 3F800000\n");
        text.Append("density ").Append(F(c.Density)).Append('\n');
        text.Append("gravity_modifier ").Append(F(c.GravityModifier)).Append('\n');
        text.Append("buoyancy ").Append(F(c.Buoyancy)).Append('\n');
        text.Append("friction ").Append(F(c.Friction)).Append('\n');
        text.Append("restitution ").Append(F(c.Restitution)).Append('\n');
        text.Append("mass ").Append(F(c.Mass)).Append('\n');
        if (c.PartStores)
            throw new InvalidOperationException("SceneObjectPart holds a float-on-water member");
        text.Append("part_stores none\n");
        if (!c.SetterBase || c.SetterOwner != typeof(PhysicsActor).Name)
            throw new InvalidOperationException("FloatOnWater resolves to " + c.SetterOwner + ", not the PhysicsActor base virtual");
        text.Append("setter_base 1\n");
        text.Append("setter_owner ").Append(c.SetterOwner).Append('\n');
        if (!c.SetterOnly)
            throw new InvalidOperationException("FloatOnWater has a getter; the flag is readable");
        text.Append("setter_get none\n");
        text.Append("call setup 1\n");
        foreach ((int beat, int value) in FloatOnWaterCalls)
            text.Append("call ").Append(beat.ToString(CultureInfo.InvariantCulture))
                .Append(' ').Append(value.ToString(CultureInfo.InvariantCulture)).Append('\n');
        int expectedCalls = FloatOnWaterCalls.Length + 1;
        if (c.Calls != expectedCalls || above.Calls != expectedCalls)
            throw new InvalidOperationException("the called runs executed " + c.Calls.ToString(CultureInfo.InvariantCulture)
                + " and " + above.Calls.ToString(CultureInfo.InvariantCulture) + " calls, not "
                + expectedCalls.ToString(CultureInfo.InvariantCulture));
        text.Append("calls_made ").Append(c.Calls.ToString(CultureInfo.InvariantCulture)).Append('\n');
        AppendFloatOnWaterCase(text, submerged);
        AppendFloatOnWaterCase(text, above);
        return text.ToString().Replace("\r\n", "\n");
    }

    /// <summary>One geometry's case block: its water facts, the measured
    /// identity of the called run with the control, and the control's trace.</summary>
    private static void AppendFloatOnWaterCase(StringBuilder text, FloatOnWaterCase c)
    {
        text.Append("case ").Append(c.Name).Append('\n');
        text.Append("water ").Append(F(c.Water)).Append('\n');
        text.Append("water_init ").Append(F(c.WaterInit)).Append('\n');
        text.Append("water_backend ").Append(F(c.WaterBackend)).Append('\n');
        if (!c.Identical)
            throw new InvalidOperationException(c.Name + " called and control runs differed");
        text.Append("identical 1\n");
        if (!c.Slept)
            throw new InvalidOperationException("the " + c.Name + " box never slept");
        text.Append("slept 1\n");
        for (int i = 0; i < c.Control.Samples.Count; i++)
        {
            Sample s = c.Control.Samples[i];
            text.Append("beat ").Append(i.ToString(CultureInfo.InvariantCulture))
                .Append(" pos ").Append(F(s.Position.X)).Append(' ').Append(F(s.Position.Y)).Append(' ').Append(F(s.Position.Z))
                .Append(" vel ").Append(F(s.Velocity.X)).Append(' ').Append(F(s.Velocity.Y)).Append(' ').Append(F(s.Velocity.Z))
                .Append(" quat ").Append(F(s.Rotation.X)).Append(' ').Append(F(s.Rotation.Y)).Append(' ').Append(F(s.Rotation.Z)).Append(' ').Append(F(s.Rotation.W))
                .Append(" awake ").Append(s.Active.ToString(CultureInfo.InvariantCulture))
                .Append('\n');
        }
    }

    private static FloatOnWaterCase CaptureFloatOnWaterCase(float water, string name)
    {
        var c = new FloatOnWaterCase { Name = name };
        var options = new HarnessOptions { RateHz = 11.0, PhysicsRateHz = 0.0, Duration = FloatOnWaterDuration };

        Scenario Scenario(bool called) => new()
        {
            Name = "float-on-water",
            Description = "A 0.5 m wood box drops 1 m onto the flat 25 m ground under water at "
                + water.ToString("R", CultureInfo.InvariantCulture)
                + (called
                    ? " m; the real SceneObjectPart.SetFloatOnWater sends 1 before the first step, a clear 0, a second 1, a non-one 2 and a resting 1 to its actor's no-op setter, and the trace must equal the control's bit for bit."
                    : " m; the control run never receives a call."),
            DefaultDuration = _ => FloatOnWaterDuration,
            Setup = run =>
            {
                if (run.PhysicsScene is not JoltScene scene)
                    throw new InvalidOperationException(name + " scene was not Jolt");
                c.Heartbeat = (float)run.Dt;
                c.GravityZ = Component(Member(scene, "DefaultGravity"), "Z");
                c.Ground = run.GroundAt(128f, 128f);
                Vector3 start = new(128f, 128f, c.Ground + 1f + ContactScenarios.BoxSize.Z * 0.5f);
                // The init water (the course's 20 m) reads first; the case
                // water goes in through SetWaterLevel as its own input, the
                // P3.2e path, before the box's first step.
                c.WaterInit = (float)Member(scene, "WaterLevel");
                scene.SetWaterLevel(water);
                c.Water = (float)Member(scene, "WaterLevel");
                c.WaterBackend = (float)Member(Member(scene, "_backend"), "_waterHeight");
                if (c.WaterInit != Course.Water || c.Water != water || c.WaterBackend != water)
                    throw new InvalidOperationException(name + " water reads " + F(c.WaterInit) + " " + F(c.Water) + " " + F(c.WaterBackend));
                HarnessPart box = PhantomScenarios.AddPart(
                    run, "box", ContactScenarios.BoxSize, start, true, false, false, true);
                if (box.Actor == null)
                    throw new InvalidOperationException("the " + name + " box has no actor");
                PhysicsActor actor = box.Actor;
                c.Box = box;
                c.Start = start;
                c.Size = ContactScenarios.BoxSize;
                c.Local = box.LocalId;
                c.Mass = actor.Mass;
                c.Density = actor.Density;
                c.GravityModifier = actor.GravModifier;
                c.Buoyancy = actor.Buoyancy;
                c.Friction = actor.Friction;
                c.Restitution = actor.Restitution;
                if (called)
                {
                    // The probes: what the compiled method reaches. The
                    // actor's runtime type resolves the property to the
                    // PhysicsActor base virtual — no override in the Jolt
                    // chain — the setter has no getter, and the part type
                    // holds no member named for the flag.
                    PropertyInfo prop = actor.GetType().GetProperty("FloatOnWater", Inst)
                        ?? throw new InvalidOperationException("FloatOnWater is missing on the actor");
                    MethodInfo setter = prop.GetSetMethod()
                        ?? throw new InvalidOperationException("FloatOnWater has no setter");
                    c.SetterBase = setter.DeclaringType == typeof(PhysicsActor);
                    c.SetterOwner = setter.DeclaringType?.Name ?? "?";
                    c.SetterOnly = prop.GetGetMethod() == null;
                    c.PartStores = HoldsFloatOnWater(typeof(SceneObjectPart));
                    // The bare probe part: the region-restore constructor,
                    // the actor of the box, and the method the row names.
                    SceneObjectPart part = new();
                    part.PhysActor = actor;
                    c.Part = part;
                    part.SetFloatOnWater(1);
                    c.Calls++;
                }
                run.Actor = actor;
                run.ActorSize = ContactScenarios.BoxSize;
            },
            Input = run =>
            {
                if (!called || c.Part == null)
                    return;
                foreach ((int beat, int value) in FloatOnWaterCalls)
                {
                    if (run.Heartbeats == beat)
                    {
                        c.Part.SetFloatOnWater(value);
                        c.Calls++;
                    }
                }
            },
        };

        try
        {
            c.Control = Harness.Run(Scenario(false), options);
            c.Called = Harness.Run(Scenario(true), options);
            RequireRun(c.Control, name + " control");
            RequireRun(c.Called, name + " called");
            c.Identical = SameTrace(c.Control, c.Called, name);
            c.Slept = SleptOnce(c.Control);
        }
        finally
        {
            // The bare part's finalizer removes the actor through
            // ParentGroup, which a probe part does not have. Clearing the
            // actor keeps any later disposal off that path; the calls are
            // all done. The clear runs on every exit: when the comparison
            // throws — which is exactly the signal that the setter stopped
            // being a no-op — a part that still holds the harness's native
            // actor would die in the finalizer and mask the real failure.
            if (c.Part != null)
            {
                c.Part.PhysActor = null;
            }
        }
        return c;
    }

    private static void RequireRun(RunResult result, string label)
    {
        if (result.PhysicsRateHz != 0)
            throw new InvalidOperationException(label + " physics rate was "
                + result.PhysicsRateHz.ToString("R", CultureInfo.InvariantCulture));
        if (result.Samples.Count != FloatOnWaterBeats)
            throw new InvalidOperationException(label + " ran "
                + result.Samples.Count.ToString(CultureInfo.InvariantCulture)
                + " heartbeats, not " + FloatOnWaterBeats.ToString(CultureInfo.InvariantCulture));
    }

    /// <summary>The closing comparison: the called run and the control run,
    /// sample by sample, every float bit, the sample time and the awake
    /// count. Throws with the beat and the field on any difference.</summary>
    private static bool SameTrace(RunResult control, RunResult called, string name)
    {
        if (control.Samples.Count != called.Samples.Count)
            throw new InvalidOperationException(name + " runs differ in length");
        for (int i = 0; i < control.Samples.Count; i++)
        {
            Sample a = control.Samples[i];
            Sample b = called.Samples[i];
            if (BitConverter.DoubleToInt64Bits(a.T) != BitConverter.DoubleToInt64Bits(b.T))
                throw new InvalidOperationException(name + " beat " + i.ToString(CultureInfo.InvariantCulture) + " time differs");
            if (!SameVec(a.Position, b.Position))
                throw new InvalidOperationException(name + " beat " + i.ToString(CultureInfo.InvariantCulture) + " position differs");
            if (!SameVec(a.Velocity, b.Velocity))
                throw new InvalidOperationException(name + " beat " + i.ToString(CultureInfo.InvariantCulture) + " velocity differs");
            if (!SameQuat(a.Rotation, b.Rotation))
                throw new InvalidOperationException(name + " beat " + i.ToString(CultureInfo.InvariantCulture) + " rotation differs");
            if (a.Active != b.Active)
                throw new InvalidOperationException(name + " beat " + i.ToString(CultureInfo.InvariantCulture) + " awake differs");
        }
        return true;
    }

    private static bool SameVec(Vector3 a, Vector3 b)
        => BitConverter.SingleToInt32Bits(a.X) == BitConverter.SingleToInt32Bits(b.X)
            && BitConverter.SingleToInt32Bits(a.Y) == BitConverter.SingleToInt32Bits(b.Y)
            && BitConverter.SingleToInt32Bits(a.Z) == BitConverter.SingleToInt32Bits(b.Z);

    private static bool SameQuat(Quaternion a, Quaternion b)
        => BitConverter.SingleToInt32Bits(a.X) == BitConverter.SingleToInt32Bits(b.X)
            && BitConverter.SingleToInt32Bits(a.Y) == BitConverter.SingleToInt32Bits(b.Y)
            && BitConverter.SingleToInt32Bits(a.Z) == BitConverter.SingleToInt32Bits(b.Z)
            && BitConverter.SingleToInt32Bits(a.W) == BitConverter.SingleToInt32Bits(b.W);

    private static bool SleptOnce(RunResult result)
    {
        bool awake = false;
        foreach (Sample s in result.Samples)
        {
            if (s.Active != 0)
                awake = true;
            else if (awake)
                return true;
        }
        return false;
    }

    /// <summary>Whether a type holds a field or property named for the flag:
    /// the part stores it nowhere, so there is nothing to scan up to. The
    /// method itself (`SetFloatOnWater`) is not a store.</summary>
    private static bool HoldsFloatOnWater(Type type)
    {
        const BindingFlags all = BindingFlags.Instance | BindingFlags.Static | BindingFlags.Public | BindingFlags.NonPublic;
        foreach (FieldInfo field in type.GetFields(all))
        {
            if (field.Name.Contains("FloatOnWater", StringComparison.OrdinalIgnoreCase))
                return true;
        }
        foreach (PropertyInfo property in type.GetProperties(all))
        {
            if (property.Name.Contains("FloatOnWater", StringComparison.OrdinalIgnoreCase))
                return true;
        }
        return false;
    }

    /// <summary>The state one capture collects: the two runs of one geometry,
    /// the box and water facts, and the probes the called run read.</summary>
    private sealed class FloatOnWaterCase
    {
        internal string Name = "";
        internal HarnessPart Box;
        internal SceneObjectPart Part;
        internal RunResult Control;
        internal RunResult Called;
        internal uint Local;
        internal Vector3 Start;
        internal Vector3 Size;
        internal float Heartbeat = float.NaN;
        internal float GravityZ = float.NaN;
        internal float Ground = float.NaN;
        internal float Water = float.NaN;
        internal float WaterInit = float.NaN;
        internal float WaterBackend = float.NaN;
        internal float Mass = float.NaN;
        internal float Density = float.NaN;
        internal float GravityModifier = float.NaN;
        internal float Buoyancy = float.NaN;
        internal float Friction = float.NaN;
        internal float Restitution = float.NaN;
        internal int Calls;
        internal bool Identical;
        internal bool Slept;
        internal bool SetterBase;
        internal bool SetterOnly;
        internal bool PartStores;
        internal string SetterOwner = "";
    }
}
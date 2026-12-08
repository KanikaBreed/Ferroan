// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The materials recording (P3.50): the four live setters on one rate-0 scene.
// The preset tables under both behaviours, the range guards' refusals and
// clamps, a static part's stored density, a lone body's mass and gravity
// factor, and then the sleep-and-wake cases: a static slab's new friction
// wakes the load resting on it, an equal pair wakes nothing, a welded child's
// preset writes its entry on the root's body and wakes the root, a lone
// body's density and gravity multiplier take at once and wake, and a welded
// child's density defers the rebuild to the next simulate. The awake bits
// read the live activation state through the body interface, the same read
// the replay makes; IsBodyAwake's step-end cache would lag one beat.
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
    // Eighty frames: the load boxes sleep by beat 77 at the latest, so beats
    // K, K+1 and K+2 all still read.
    const float MaterialsDuration = 80f / 11f;
    const int MaterialsMaxSleep = 77;

    const uint MaterialsSlab = 5201;
    const uint MaterialsLoad = 5202;
    const uint MaterialsSlab2 = 5203;
    const uint MaterialsLoad2 = 5204;
    const uint MaterialsRoot = 5205;
    const uint MaterialsChild = 5206;
    const uint MaterialsPreset = 5207;
    const uint MaterialsWeight = 5208;
    const uint MaterialsModulus = 5209;

    static string MaterialsText()
    {
        string first = CaptureMaterials();
        string second = CaptureMaterials();
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("materials recording differed between two reads");
        return first;
    }

    static string CaptureMaterials()
    {
        var setup = new StringBuilder();
        var beats = new StringBuilder();
        PhysicsActor slab = null, load = null, slab2 = null, load2 = null;
        PhysicsActor lroot = null, lchild = null, preset = null, weight = null, modulus = null;
        int sleepIndex = -1;
        float gravityX = float.NaN, gravityY = float.NaN, gravityZ = float.NaN;
        float heartbeat = float.NaN;
        int collisionSteps = -1;

        bool Awake(PhysicsActor actor) => LiveActive(BodyState(actor));

        bool AllAsleep()
            => !Awake(load) && !Awake(load2) && !Awake(lroot) && !Awake(weight) && !Awake(modulus);

        // The prim lines the replay places from: the create-time state, before
        // any setter runs. Every prim is an axis-aligned box at identity.
        void AppendPrimLine(StringBuilder into, string name, PhysicsActor actor, PhysicsActor root)
        {
            Vector3 size = actor.Size;
            Vector3 pos = actor.Position;
            into.Append("prim ").Append(name)
                .Append(" local ").Append(actor.LocalID.ToString(CultureInfo.InvariantCulture))
                .Append(" size ").Append(F(size.X)).Append(' ').Append(F(size.Y)).Append(' ').Append(F(size.Z))
                .Append(" pos ").Append(F(pos.X)).Append(' ').Append(F(pos.Y)).Append(' ').Append(F(pos.Z))
                .Append(" physical ").Append(OnOff((bool)Member(actor, "_isPhysical")))
                .Append(" link ").Append(root.LocalID.ToString(CultureInfo.InvariantCulture))
                .Append(" density ").Append(F(actor.Density))
                .Append(" friction ").Append(F(actor.Friction))
                .Append(" restitution ").Append(F(actor.Restitution))
                .Append(" grav ").Append(F(actor.GravModifier))
                .Append(" buoy ").Append(F(actor.Buoyancy))
                .Append('\n');
        }

        // One part's create-time state. The welded pair's mass reads "-"
        // before the first simulate: C# keeps their two bodies until then and
        // the replay welds at placement, so only the stored fields compare;
        // the `weld` line at beat 1 carries the compound's mass.
        void AppendInitLine(StringBuilder into, string name, PhysicsActor actor, bool recordMass)
        {
            (object Backend, object Body, object Record) state = BodyState(actor);
            into.Append("init ").Append(name)
                .Append(" local ").Append(actor.LocalID.ToString(CultureInfo.InvariantCulture))
                .Append(" physical ").Append(OnOff((bool)Member(actor, "_isPhysical")))
                .Append(" friction ").Append(F(actor.Friction))
                .Append(" restitution ").Append(F(actor.Restitution))
                .Append(" density ").Append(F(actor.Density))
                .Append(" grav ").Append(F(actor.GravModifier))
                .Append(" buoy ").Append(F(actor.Buoyancy))
                .Append(" recmass ").Append(recordMass ? F(MaterialsMass(state.Record)) : "-")
                .Append(" awake ").Append(OnOff(LiveActive(state.Backend, state.Record)))
                .Append('\n');
        }

        void AppendDensityLine(StringBuilder into, string prefix, string input, PhysicsActor actor)
        {
            into.Append(prefix).Append(' ').Append(input)
                .Append(' ').Append(F(actor.Density))
                .Append(' ').Append(F(MaterialsMass(BodyState(actor).Record)))
                .Append('\n');
        }

        void AppendGravLine(StringBuilder into, string prefix, string input, PhysicsActor actor)
        {
            into.Append(prefix).Append(' ').Append(input)
                .Append(' ').Append(F(actor.GravModifier))
                .Append(' ').Append(F(MaterialsGravityFactor(BodyState(actor).Record)))
                .Append('\n');
        }

        // The first simulate welded the pair into one compound: its mass is
        // the sum of the parts' volumes at their densities, and it is awake.
        void WeldPhase()
        {
            (object Backend, object Body, object Record) state = BodyState(lroot);
            float mass = MaterialsMass(state.Record);
            beats.Append("weld lroot ").Append(F(mass))
                .Append(' ').Append(OnOff(LiveActive(state.Backend, state.Record)))
                .Append(" child lchild ").Append(F(lchild.Friction)).Append(' ').Append(F(lchild.Restitution))
                .Append(' ').Append(F(lchild.Density)).Append(' ').Append(F(lchild.GravModifier))
                .Append('\n');
            if (mass != 11.25f)
                throw new InvalidOperationException("the first simulate did not weld to 11.25: " + F(mass));
        }

        // The sleep beat found: every setter runs, and the reads follow it at
        // once, on the live state.
        void WakePhase()
        {
            // An equal density and an equal gravity multiplier also run
            // nothing: the unchanged early returns of `Density` and
            // `GravModifier` (`JoltPrim.cs` 1300 and 1443), and no wake.
            // These read first, before the setters below wake their bodies.
            weight.Density = weight.Density;
            beats.Append("nowake weight density ").Append(F(weight.Density))
                .Append(' ').Append(F(MaterialsMass(BodyState(weight).Record)))
                .Append(' ').Append(OnOff(Awake(weight)))
                .Append('\n');
            if (Awake(weight))
                throw new InvalidOperationException("an equal density woke the weight");

            modulus.GravModifier = modulus.GravModifier;
            beats.Append("nowake modulus grav ").Append(F(modulus.GravModifier))
                .Append(' ').Append(F(MaterialsGravityFactor(BodyState(modulus).Record)))
                .Append(' ').Append(OnOff(Awake(modulus)))
                .Append('\n');
            if (Awake(modulus))
                throw new InvalidOperationException("an equal gravity woke the modulus");

            // A static part's new friction wakes what rests on it.
            slab.Friction = 0.9f;
            beats.Append("wake slab friction ").Append(F(0.9f))
                .Append(' ').Append(F(slab.Friction)).Append(' ').Append(F(slab.Restitution))
                .Append(" load ").Append(OnOff(Awake(load)))
                .Append('\n');
            if (!Awake(load))
                throw new InvalidOperationException("the load did not wake on the slab's friction");

            // An equal pair runs nothing: SetContactMaterial's early return,
            // and no wake.
            slab2.Friction = slab2.Friction;
            beats.Append("nowake slab2 friction ").Append(F(slab2.Friction))
                .Append(' ').Append(F(slab2.Restitution))
                .Append(" load2 ").Append(OnOff(Awake(load2)))
                .Append('\n');
            if (Awake(load2))
                throw new InvalidOperationException("an equal pair woke the load2");

            // The struck child's preset writes its entry on the root's body
            // and wakes the root; the root's own pair stays.
            lchild.SetMaterial(6);
            (object Backend, object Body, object Record) root = BodyState(lroot);
            (float Friction, float Restitution) part = MaterialsPartEntry(root.Backend, root.Record)
                ?? throw new InvalidOperationException("the child has no part entry");
            beats.Append("child preset 6 ").Append(F(lchild.Friction)).Append(' ').Append(F(lchild.Restitution))
                .Append(' ').Append(F(part.Friction)).Append(' ').Append(F(part.Restitution))
                .Append(' ').Append(F(MaterialsFriction(root.Record))).Append(' ').Append(F(MaterialsRestitution(root.Record)))
                .Append(" root ").Append(OnOff(Awake(lroot)))
                .Append('\n');
            if (!Awake(lroot))
                throw new InvalidOperationException("the root did not wake on its child's preset");
            if (part.Friction != 0.9f || part.Restitution != 0.9f)
                throw new InvalidOperationException("the child's part entry is not rubber");

            // A lone body's density takes the new mass at once and wakes it.
            weight.Density = 1500f;
            beats.Append("weight density ").Append(F(1500f))
                .Append(' ').Append(F(weight.Density))
                .Append(' ').Append(F(MaterialsMass(BodyState(weight).Record)))
                .Append(' ').Append(OnOff(Awake(weight)))
                .Append('\n');
            if (!Awake(weight))
                throw new InvalidOperationException("the weight did not wake on its density");

            // A lone body's gravity multiplier writes the script factor and
            // wakes it.
            modulus.GravModifier = 2f;
            beats.Append("modulus grav ").Append(F(2f))
                .Append(' ').Append(F(modulus.GravModifier))
                .Append(' ').Append(F(MaterialsGravityFactor(BodyState(modulus).Record)))
                .Append(' ').Append(OnOff(Awake(modulus)))
                .Append('\n');
            if (!Awake(modulus))
                throw new InvalidOperationException("the modulus did not wake on its gravity");
        }

        // A welded child's density marks the root for the next simulate's
        // rebuild: the mass this side of it is still the old one.
        void ChildDensityPhase()
        {
            lchild.Density = 1500f;
            (object Backend, object Body, object Record) state = BodyState(lroot);
            float mass = MaterialsMass(state.Record);
            beats.Append("linkset density ").Append(F(1500f))
                .Append(' ').Append(F(lchild.Density))
                .Append(' ').Append(F(mass))
                .Append(' ').Append(OnOff(LiveActive(state.Backend, state.Record)))
                .Append('\n');
            if (mass != 11.25f)
                throw new InvalidOperationException("the rebuild ran before the next simulate: " + F(mass));
        }

        // The rebuild took the child's density: the compound's mass is the sum
        // at the new densities, the child's entry survived it, and the body is
        // awake.
        void RebuiltPhase()
        {
            (object Backend, object Body, object Record) state = BodyState(lroot);
            float mass = MaterialsMass(state.Record);
            (float Friction, float Restitution) part = MaterialsPartEntry(state.Backend, state.Record)
                ?? throw new InvalidOperationException("the rebuilt root has no part entry");
            beats.Append("linkset rebuilt ").Append(F(mass))
                .Append(' ').Append(OnOff(LiveActive(state.Backend, state.Record)))
                .Append(' ').Append(F(part.Friction)).Append(' ').Append(F(part.Restitution))
                .Append('\n');
            if (mass != 11.875f)
                throw new InvalidOperationException("the rebuild did not take the child's density: " + F(mass));
        }

        var scenario = new Scenario
        {
            Name = "materials",
            Description = "The four live setters: preset tables, refusals and clamps, the mass and gravity writes, and the sleep-and-wake cases on a static slab, a welded pair and lone bodies.",
            DefaultDuration = _ => MaterialsDuration,
            Setup = run =>
            {
                PhysicsScene scene = run.PhysicsScene;
                object gravity = Member(scene, "DefaultGravity");
                gravityX = Component(gravity, "X");
                gravityY = Component(gravity, "Y");
                gravityZ = Component(gravity, "Z");
                collisionSteps = (int)Member(scene, "CollisionSteps");
                heartbeat = (float)run.Dt;
                PrimitiveBaseShape box = PrimitiveBaseShape.CreateBox();
                // Two static slabs with a load resting on each, a welded pair,
                // a preset box, and two lone bodies for the wake cases. The
                // pair's bottoms are flush so it lands level.
                slab = run.AddPart(box, new Vector3(4f, 4f, 0.5f), new Vector3(40f, 40f, 27.75f), Quaternion.Identity, false, MaterialsSlab);
                load = run.AddPart(box, new Vector3(0.5f, 0.5f, 0.5f), new Vector3(40f, 40f, 29f), Quaternion.Identity, true, MaterialsLoad);
                slab2 = run.AddPart(box, new Vector3(4f, 4f, 0.5f), new Vector3(80f, 40f, 27.75f), Quaternion.Identity, false, MaterialsSlab2);
                load2 = run.AddPart(box, new Vector3(0.5f, 0.5f, 0.5f), new Vector3(80f, 40f, 29f), Quaternion.Identity, true, MaterialsLoad2);
                lroot = run.AddPart(box, new Vector3(1f, 1f, 1f), new Vector3(120f, 40f, 26f), Quaternion.Identity, true, MaterialsRoot);
                lchild = run.AddPart(box, new Vector3(0.5f, 0.5f, 0.5f), new Vector3(120.75f, 40f, 25.75f), Quaternion.Identity, true, MaterialsChild, lroot);
                preset = run.AddPart(box, new Vector3(1f, 1f, 1f), new Vector3(160f, 40f, 30f), Quaternion.Identity, true, MaterialsPreset);
                weight = run.AddPart(box, new Vector3(0.5f, 0.5f, 0.5f), new Vector3(200f, 40f, 26f), Quaternion.Identity, true, MaterialsWeight);
                modulus = run.AddPart(box, new Vector3(0.5f, 0.5f, 0.5f), new Vector3(220f, 40f, 26f), Quaternion.Identity, true, MaterialsModulus);
                run.Actor = slab;
                run.ActorSize = slab.Size;
                AppendPrimLine(setup, "slab", slab, slab);
                AppendPrimLine(setup, "load", load, load);
                AppendPrimLine(setup, "slab2", slab2, slab2);
                AppendPrimLine(setup, "load2", load2, load2);
                AppendPrimLine(setup, "lroot", lroot, lroot);
                AppendPrimLine(setup, "lchild", lchild, lroot);
                AppendPrimLine(setup, "preset", preset, preset);
                AppendPrimLine(setup, "weight", weight, weight);
                AppendPrimLine(setup, "modulus", modulus, modulus);
                AppendInitLine(setup, "slab", slab, true);
                AppendInitLine(setup, "load", load, true);
                AppendInitLine(setup, "slab2", slab2, true);
                AppendInitLine(setup, "load2", load2, true);
                AppendInitLine(setup, "lroot", lroot, false);
                AppendInitLine(setup, "lchild", lchild, false);
                AppendInitLine(setup, "preset", preset, true);
                AppendInitLine(setup, "weight", weight, true);
                AppendInitLine(setup, "modulus", modulus, true);

                // The preset tables: the InWorldz default first, then the
                // Second Life move, then back. Wood's row is the create-time
                // pair the setters started from.
                for (int m = 0; m < 8; m++)
                {
                    preset.SetMaterial(m);
                    setup.Append("preset inworldz ").Append(m.ToString(CultureInfo.InvariantCulture))
                        .Append(' ').Append(F(preset.Friction)).Append(' ').Append(F(preset.Restitution))
                        .Append('\n');
                }
                SetBasicForces(scene, "SecondLife");
                for (int m = 0; m < 8; m++)
                {
                    preset.SetMaterial(m);
                    setup.Append("preset secondlife ").Append(m.ToString(CultureInfo.InvariantCulture))
                        .Append(' ').Append(F(preset.Friction)).Append(' ').Append(F(preset.Restitution))
                        .Append('\n');
                }
                SetBasicForces(scene, "InWorldz");
                preset.SetMaterial(0);
                setup.Append("preset restore 0 ").Append(F(preset.Friction)).Append(' ').Append(F(preset.Restitution)).Append('\n');

                // Indices outside the table are ignored: the stored pair stays.
                preset.SetMaterial(8);
                setup.Append("preset ignore 8 ").Append(F(preset.Friction)).Append(' ').Append(F(preset.Restitution)).Append('\n');
                preset.SetMaterial(-1);
                setup.Append("preset ignore -1 ").Append(F(preset.Friction)).Append(' ').Append(F(preset.Restitution)).Append('\n');

                // The range guards' clamps, in order, each from the last.
                preset.Friction = 300f;
                setup.Append("preset clamp friction ").Append(F(300f))
                    .Append(' ').Append(F(preset.Friction)).Append(' ').Append(F(preset.Restitution)).Append('\n');
                preset.Restitution = 2f;
                setup.Append("preset clamp restitution ").Append(F(2f))
                    .Append(' ').Append(F(preset.Friction)).Append(' ').Append(F(preset.Restitution)).Append('\n');
                preset.Friction = -5f;
                setup.Append("preset clamp friction ").Append(F(-5f))
                    .Append(' ').Append(F(preset.Friction)).Append(' ').Append(F(preset.Restitution)).Append('\n');
                preset.Restitution = -1f;
                setup.Append("preset clamp restitution ").Append(F(-1f))
                    .Append(' ').Append(F(preset.Friction)).Append(' ').Append(F(preset.Restitution)).Append('\n');

                // A distinctive pair, then the refusals: the stored pair stays.
                preset.Friction = 0.7f;
                preset.Restitution = 0.3f;
                setup.Append("preset pair ").Append(F(preset.Friction)).Append(' ').Append(F(preset.Restitution)).Append('\n');
                preset.Friction = float.NaN;
                setup.Append("preset reject friction ").Append(F(preset.Friction)).Append(' ').Append(F(preset.Restitution)).Append('\n');
                preset.Restitution = float.PositiveInfinity;
                setup.Append("preset reject restitution ").Append(F(preset.Friction)).Append(' ').Append(F(preset.Restitution)).Append('\n');

                // The density cases on the lone dynamic body: the stored
                // density and the body's mass.
                preset.Density = 2000f;
                AppendDensityLine(setup, "preset density", F(2000f), preset);
                preset.Density = float.NaN;
                setup.Append("preset reject density ").Append(F(preset.Density))
                    .Append(' ').Append(F(MaterialsMass(BodyState(preset).Record))).Append('\n');
                preset.Density = 30000f;
                AppendDensityLine(setup, "preset density", F(30000f), preset);
                preset.Density = 0.5f;
                AppendDensityLine(setup, "preset density", F(0.5f), preset);

                // A static part stores the density and takes no mass.
                slab.Density = 500f;
                AppendDensityLine(setup, "slab density", F(500f), slab);

                // The gravity multiplier cases: the stored value and the body's
                // factor. The last value flies the preset box upward; nothing
                // reads its position.
                preset.GravModifier = 0.5f;
                AppendGravLine(setup, "preset grav", F(0.5f), preset);
                preset.GravModifier = 50f;
                AppendGravLine(setup, "preset grav", F(50f), preset);
                preset.GravModifier = -2f;
                AppendGravLine(setup, "preset grav", F(-2f), preset);
                preset.GravModifier = float.NaN;
                setup.Append("preset reject grav ").Append(F(preset.GravModifier))
                    .Append(' ').Append(F(MaterialsGravityFactor(BodyState(preset).Record))).Append('\n');

                // A child's multiplier is kept on the child; the root's body
                // factor stays the root's.
                lchild.GravModifier = 0.25f;
                setup.Append("lchild grav ").Append(F(0.25f))
                    .Append(' ').Append(F(lchild.GravModifier))
                    .Append(' ').Append(F(MaterialsGravityFactor(BodyState(lroot).Record)))
                    .Append('\n');
            },
            Input = run =>
            {
                int k = run.Heartbeats;
                if (k == 1)
                    WeldPhase();
                if (sleepIndex < 0)
                {
                    if (k >= 1 && AllAsleep())
                        sleepIndex = k;
                    else
                        return;
                }
                if (k == sleepIndex)
                    WakePhase();
                else if (k == sleepIndex + 1)
                    ChildDensityPhase();
                else if (k == sleepIndex + 2)
                    RebuiltPhase();
            },
        };
        RunResult result = Harness.Run(scenario, new HarnessOptions
        {
            PhysicsRateHz = 0,
            Duration = MaterialsDuration,
            WarmUpStep = false,
        });
        if (result.PhysicsRateHz != 0)
            throw new InvalidOperationException("materials physics rate was " + result.PhysicsRateHz.ToString("R", CultureInfo.InvariantCulture));
        if (sleepIndex < 1 || sleepIndex > MaterialsMaxSleep)
            throw new InvalidOperationException("materials sleep index was " + sleepIndex.ToString(CultureInfo.InvariantCulture));
        if (result.Samples.Count < sleepIndex + 3)
            throw new InvalidOperationException(
                "materials samples were " + result.Samples.Count.ToString(CultureInfo.InvariantCulture)
                + " for sleep index " + sleepIndex.ToString(CultureInfo.InvariantCulture));

        var text = new StringBuilder();
        text.Append("format 1\n");
        text.Append("channel harness\n");
        text.Append("scenario materials\n");
        text.Append("baseline ").Append(Baseline).Append('\n');
        text.Append("source_setters JoltPrim.cs 1292-1311\n");
        text.Append("source_applymass JoltPrim.cs 1322-1365\n");
        text.Append("source_material JoltPrim.cs 1382-1432\n");
        text.Append("source_preset JoltPrim.cs 84-114\n");
        text.Append("source_grav JoltPrim.cs 1436-1447\n");
        text.Append("source_scriptgrav JoltPrim.cs 1802-1819\n");
        text.Append("source_wakebody JoltPrim.cs 1126-1140\n");
        text.Append("source_restson JoltPrim.cs 1129-1137\n");
        text.Append("source_wake JoltScene.cs 3434-3465\n");
        text.Append("source_partmaterial JoltPhysicsBackend.cs 2661-2690\n");
        text.Append("source_setgrav JoltPhysicsBackend.cs 2782-2795\n");
        text.Append("source_dirty JoltScene.cs 2743-2787\n");
        text.Append("source_simulate JoltScene.cs 2798-2829\n");
        text.Append("source_rebuild JoltPrim.cs 2070-2131\n");
        text.Append("source_createbody JoltPrim.cs 569-660\n");
        text.Append("rate_hz 11\n");
        text.Append("physics_rate_hz 0\n");
        text.Append("samples ").Append(result.Samples.Count.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("sleep_index ").Append(sleepIndex.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("beats 0 1 ").Append(sleepIndex.ToString(CultureInfo.InvariantCulture))
            .Append(' ').Append((sleepIndex + 1).ToString(CultureInfo.InvariantCulture))
            .Append(' ').Append((sleepIndex + 2).ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("terrain ").Append(F(Course.Ground)).Append('\n');
        text.Append("heartbeat ").Append(F(heartbeat)).Append('\n');
        text.Append("collision_steps ").Append(collisionSteps.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("gravity ").Append(F(gravityX)).Append(' ').Append(F(gravityY)).Append(' ').Append(F(gravityZ)).Append('\n');
        text.Append("reads 2\n");
        text.Append('\n');
        text.Append(setup);
        text.Append(beats);
        return text.ToString();
    }

    // The backend's record for one actor's body, and the live reads over it.
    // FlagSnap.Read's lookup (RecordOracle.cs 1017-1050); the awake bit reads
    // the body interface's IsActive, not IsBodyAwake's step-end cache
    // (JoltPhysicsBackend.cs 2986-2987), so a wake between steps reads at
    // once, as the replay's prim_read does.

    static (object Backend, object Body, object Record) BodyState(PhysicsActor actor)
    {
        object backend = Member(actor, "_backend");
        object body = Member(actor, "_body");
        object table = Member(backend, "_bodies");
        object raw = Member(body, "Value");
        if (raw is not uint handle)
            throw new InvalidOperationException("body handle is not a uint");
        MethodInfo tryGet = table.GetType().GetMethod("TryGet")
            ?? throw new InvalidOperationException("TryGet is missing");
        object[] args = { handle, null };
        if (tryGet.Invoke(table, args) is not bool found || !found || args[1] == null)
            throw new InvalidOperationException("body record is missing");
        return (backend, body, args[1]);
    }

    static bool LiveActive((object Backend, object Body, object Record) state)
        => LiveActive(state.Backend, state.Record);

    static bool LiveActive(object backend, object record)
    {
        uint native = (uint)Member(record, "NativeBodyId");
        object iface = Member(backend, "_bodyInterface");
        MethodInfo get = iface.GetType().GetMethod("IsActive")
            ?? throw new InvalidOperationException("IsActive is missing");
        ParameterInfo parameter = get.GetParameters().FirstOrDefault()
            ?? throw new InvalidOperationException("IsActive has no body");
        Type bodyId = parameter.ParameterType.IsByRef
            ? parameter.ParameterType.GetElementType()
            : parameter.ParameterType;
        object id = Activator.CreateInstance(bodyId, native)
            ?? throw new InvalidOperationException("body id was not created");
        object value = get.Invoke(iface, new[] { id })
            ?? throw new InvalidOperationException("IsActive returned nothing");
        return value is bool active && active;
    }

    static float MaterialsMass(object record) => (float)Member(record, "Mass");

    static float MaterialsGravityFactor(object record) => (float)Member(record, "GravityFactor");

    static float MaterialsFriction(object record) => (float)Member(record, "Friction");

    static float MaterialsRestitution(object record) => (float)Member(record, "Restitution");

    // The child's entry in the root compound's part-material arrays
    // (SetBodyPartMaterial, JoltPhysicsBackend.cs 2661-2690): the arrays are
    // in child order, so the index is the child's position in
    // CompoundChildUserData. Null for a body whose shape is not a compound.
    static (float Friction, float Restitution)? MaterialsPartEntry(object backend, object record)
    {
        object shapeId = Member(record, "Shape");
        object raw = Member(shapeId, "Value");
        if (raw is not uint shapeHandle)
            throw new InvalidOperationException("shape handle is not a uint");
        object shapes = Member(backend, "_shapes");
        MethodInfo tryGet = shapes.GetType().GetMethod("TryGet")
            ?? throw new InvalidOperationException("TryGet is missing");
        object[] args = { shapeHandle, null };
        if (tryGet.Invoke(shapes, args) is not bool found || !found || args[1] == null)
            throw new InvalidOperationException("shape record is missing");
        object shapeRec = args[1];
        FieldInfo cd = shapeRec.GetType().GetField("CompoundChildUserData")
            ?? throw new InvalidOperationException("CompoundChildUserData is missing");
        uint[] userData = (uint[])cd.GetValue(shapeRec);
        if (userData == null)
            return null;
        int index = Array.IndexOf(userData, MaterialsChild);
        if (index < 0)
            throw new InvalidOperationException("the child is not in the compound");
        FieldInfo pf = record.GetType().GetField("PartFriction")
            ?? throw new InvalidOperationException("PartFriction is missing");
        FieldInfo pr = record.GetType().GetField("PartRestitution")
            ?? throw new InvalidOperationException("PartRestitution is missing");
        float[] frictions = (float[])pf.GetValue(record);
        float[] restitutions = (float[])pr.GetValue(record);
        if (frictions == null || restitutions == null || index >= frictions.Length)
            return null;
        return (frictions[index], restitutions[index]);
    }
}
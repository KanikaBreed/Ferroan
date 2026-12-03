// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// An uncut resize and a sphere reshape, then Halcyon's size hold.
// Two sides under 0.009 m, and two sides over 128 m, leave the physical
// flag set and the body kinematic. A later size that fits lets it fall.
// A non-finite size is rejected. Object cost is the shape count, and NONE is 0.

using System.Globalization;
using System.Text;
using Num = System.Numerics;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Region.Framework.Scenes;
using OpenSim.Region.PhysicsModules.Jolt;
using OpenSim.Region.PhysicsModules.Jolt.Harness;
using OpenSim.Region.PhysicsModules.SharedBase;

namespace Ferroan.JoltConfigOracle;

static partial class RecordOracle
{
    const float ResizeField = 10f;
    const int ResizeFell = 3;

    static string ResizeText()
    {
        string first = CaptureResize();
        string second = CaptureResize();
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("resize recording differed between two reads");
        return first;
    }

    static string CaptureResize()
    {
        var lines = new List<string>();
        float gravityZ = float.NaN;
        float damping = float.NaN;
        float heartbeat = float.NaN;
        int collisionSteps = -1;
        PhysicsActor mass = null;
        PhysicsActor small = null;
        PhysicsActor wide = null;
        PhysicsActor turned = null;
        PhysicsActor fallingRoot = null;
        PhysicsActor fallingChild = null;
        PhysicsActor linkRoot = null;
        PhysicsActor linkChild = null;

        void ActorLine(string name, int step)
        {
            PhysicsActor actor = name switch
            {
                "small" => small,
                "wide" => wide,
                "turned" => turned,
                "root" => linkRoot,
                _ => throw new InvalidOperationException(name),
            };
            if (actor == null)
                throw new InvalidOperationException(name + " was not created");
            Vector3 pos = actor.Position;
            Vector3 size = actor.Size;
            Vector3 vel = actor.Velocity;
            lines.Add(
                "actor " + name
                + " step " + step.ToString(CultureInfo.InvariantCulture)
                + " held " + OnOff((bool)Member(actor, "_sizeHeld"))
                + " physical " + OnOff(actor.IsPhysical)
                + " motion " + ResizeMotion(actor)
                + " handle " + ToggleHandle(actor).ToString(CultureInfo.InvariantCulture)
                + " sx " + F(size.X) + " sy " + F(size.Y) + " sz " + F(size.Z)
                + " px " + F(pos.X) + " py " + F(pos.Y) + " pz " + F(pos.Z)
                + " vx " + F(vel.X) + " vy " + F(vel.Y) + " vz " + F(vel.Z));
        }

        void LinkLine(int step)
        {
            ActorLine("root", step);
            // ActorLine writes "actor root". The link witness keeps that text and a link prefix.
            string last = lines[lines.Count - 1];
            lines[lines.Count - 1] = "link " + last;
        }

        var scenario = new Scenario
        {
            Name = "resize",
            DefaultDuration = _ => (ResizeFell + 1) / 11f,
            Setup = run =>
            {
                if (run.PhysicsScene is not JoltScene scene)
                    throw new InvalidOperationException("resize scene was not Jolt");
                int region = (int)Member(scene, "_regionSizeX");
                float[] map = new float[region * region];
                for (int i = 0; i < map.Length; i++)
                    map[i] = ResizeField;
                scene.SetTerrain(map);
                object gravity = Member(scene, "DefaultGravity");
                gravityZ = Component(gravity, "Z");
                damping = (float)Member(scene, "PrimLinearDamping");
                collisionSteps = (int)Member(scene, "CollisionSteps");
                heartbeat = (float)run.Dt;
                PrimitiveBaseShape box = PrimitiveBaseShape.CreateBox();
                var one = new Vector3(1f, 1f, 1f);
                mass = run.AddPart(box, one, new Vector3(40f, 40f, 40f), Quaternion.Identity, true, 7701);
                small = run.AddPart(box, one, new Vector3(40f, 80f, 200f), Quaternion.Identity, true, 7702);
                wide = run.AddPart(box, one, new Vector3(180f, 180f, 20f), Quaternion.Identity, true, 7703);
                turned = run.AddPart(box, one, new Vector3(128f, 40f, 120f), Quaternion.Identity, true, 7704);
                run.Actor = mass;
                run.ActorSize = one;

                lines.Add("mass box1 " + F(mass.Mass));
                if (!mass.PhysicsCostIsShapeCount)
                    throw new InvalidOperationException("physics cost was scaled");
                var part = new SceneObjectPart { PhysActor = mass, PhysicsShapeType = (byte)PhysShapeType.prim };
                lines.Add("cost prim " + F(part.PhysicsCost));
                lines.Add("cost actor " + F(mass.PhysicsCost));
                part.PhysicsShapeType = (byte)PhysShapeType.none;
                lines.Add("cost none " + F(part.PhysicsCost));
                // A part with no parent cannot leave physics. Drop the actor first so its
                // finalizer does not call RemoveFromPhysics through a null scene.
                part.PhysActor = null;
                GC.SuppressFinalize(part);

                mass.Size = new Vector3(2f, 2f, 2f);
                lines.Add("mass box2 " + F(mass.Mass));
                mass.Shape = PrimitiveBaseShape.CreateSphere();
                lines.Add("mass sphere " + F(mass.Mass));
                Vector3 beforeNaN = mass.Size;
                mass.Size = new Vector3(float.NaN, 1f, 1f);
                Vector3 afterNaN = mass.Size;
                if (afterNaN != beforeNaN)
                    throw new InvalidOperationException("non-finite size changed the prim");
                lines.Add("nan sx " + F(afterNaN.X) + " sy " + F(afterNaN.Y) + " sz " + F(afterNaN.Z));

                mass.Size = new Vector3(2f, 1f, 1f);
                lines.Add("mass ellipsoid " + F(mass.Mass));
                lines.Add("shape ellipsoid " + Member(mass, "_shapeKind"));
                lines.Add("cost ellipsoid " + F(mass.PhysicsCost));
                lines.Add("volume ellipsoid " + F((float)(double)Member(mass, "_massVolume")));
                mass.IsPhysical = false;
                lines.Add("shape staticEllipsoid " + Member(mass, "_shapeKind"));
                mass.Size = new Vector3(2f);
                lines.Add("shape staticSphere " + Member(mass, "_shapeKind"));
                mass.IsPhysical = true;
                lines.Add("mass remadeSphere " + F(mass.Mass));

                small.Size = new Vector3(0.008f, 0.008f, 1f);
                wide.Size = new Vector3(129f, 129f, 1f);
                Quaternion yaw = Quaternion.CreateFromAxisAngle(0f, 0f, 1f, MathF.PI / 4f);
                turned.Orientation = yaw;
                turned.Size = new Vector3(100f, 100f, 100f);
                ActorLine("small", 0);
                ActorLine("wide", 0);
                ActorLine("turned", 0);
                wide.Selected = true;
                wide.Size = Vector3.One;
                lines.Add("selected fitting " + ResizeMotion(wide));
                wide.Selected = false;
                wide.HoldStill();
                wide.Size = new Vector3(257f, 1f, 1f);
                wide.Size = Vector3.One;
                lines.Add("independent fitting " + ResizeMotion(wide));
                wide.ReleaseHold();

                var min = new Num.Vector3(float.PositiveInfinity);
                var max = new Num.Vector3(float.NegativeInfinity);
                var rotation = new Num.Quaternion(yaw.X, yaw.Y, yaw.Z, yaw.W);
                HalcyonPhysicalLimits.Include(
                    new Num.Vector3(128f, 40f, 120f), rotation, new Num.Vector3(100f, 100f, 100f), ref min, ref max);
                Num.Vector3 extent = max - min;
                HalcyonPhysicalLimits.Verdict verdict = HalcyonPhysicalLimits.Check(extent.X, extent.Y, extent.Z);
                lines.Add(
                    "include px " + F(128f) + " py " + F(40f) + " pz " + F(120f)
                    + " sx " + F(100f) + " sy " + F(100f) + " sz " + F(100f)
                    + " qx " + F(yaw.X) + " qy " + F(yaw.Y) + " qz " + F(yaw.Z) + " qw " + F(yaw.W)
                    + " ex " + F(extent.X) + " ey " + F(extent.Y) + " ez " + F(extent.Z)
                    + " verdict " + verdict);

                // Each part fits. The child's yaw makes the pair too large on two axes.
                var linkSize = new Vector3(130f, 10f, 10f);
                var linkAt = new Vector3(20f, 20f, 200f);
                Quaternion yaw90 = Quaternion.CreateFromAxisAngle(0f, 0f, 1f, MathF.PI / 2f);
                linkRoot = run.AddPart(box, linkSize, linkAt, Quaternion.Identity, true, 7705);
                linkChild = run.AddPart(box, linkSize, linkAt, yaw90, true, 7706, linkRoot);
                lines.Add("link alone root " + ExtentVerdict(linkAt, Quaternion.Identity, linkSize));
                lines.Add("link alone child " + ExtentVerdict(linkAt, yaw90, linkSize));
                lines.Add("link combined " + ExtentVerdictPair(linkAt, Quaternion.Identity, linkSize, linkAt, yaw90, linkSize));
                lines.Add(
                    "link child qx " + F(yaw90.X) + " qy " + F(yaw90.Y)
                    + " qz " + F(yaw90.Z) + " qw " + F(yaw90.W)
                    + " sx " + F(linkSize.X) + " sy " + F(linkSize.Y) + " sz " + F(linkSize.Z));
                LinkLine(0);
                fallingRoot = run.AddPart(box, one, new Vector3(40f, 140f, 1000f), Quaternion.Identity, true, 7707);
                fallingChild = run.AddPart(box, one, fallingRoot.Position, Quaternion.Identity, true, 7708, fallingRoot);
                turned.Size = Vector3.One;
            },
            Input = run =>
            {
                if (run.Heartbeats == 1)
                {
                    ActorLine("small", 1);
                    LinkLine(1);
                    turned.Size = new Vector3(100f);
                    lines.Add("turned afterStep " + ResizeMotion(turned));
                }
                else if (run.Heartbeats == 2 && small != null && linkChild != null)
                {
                    small.Size = new Vector3(1f, 1f, 1f);
                    ActorLine("small", 2);
                    linkChild.Size = new Vector3(10f, 10f, 10f);
                    LinkLine(2);
                }
                else if (run.Heartbeats == ResizeFell)
                {
                    ActorLine("small", ResizeFell);
                    LinkLine(ResizeFell);
                }
                else if (run.Heartbeats == 120) {
                    fallingChild.Size = new Vector3(2f);
                    lines.Add("fallingLink resized " + ResizeMotion(fallingRoot) + " held " + OnOff((bool)Member(fallingRoot,"_sizeHeld")));
                    RecordIndependentHold(wide, lines);
                }
            },
        };
        RunResult result = Harness.Run(scenario, new HarnessOptions
        {
            RateHz = 11.0,
            PhysicsRateHz = 0.0,
            Duration = 122 / 11f,
            WarmUpStep = false,
        });
        if (result.PhysicsRateHz != 0)
            throw new InvalidOperationException("resize physics rate was not 0");
        RequireResize(lines, gravityZ);

        var text = new StringBuilder();
        text.Append("format 1\n");
        text.Append("channel harness\n");
        text.Append("scenario resize\n");
        text.Append("baseline ").Append(Baseline).Append('\n');
        text.Append("source_limits HalcyonPhysicalLimits.cs 63-101\n");
        text.Append("source_size JoltPrim.cs 338-363\n");
        text.Append("source_count JoltPrim.cs 269-277\n");
        text.Append("source_cost SceneObjectPart.cs 1882-1903\n");
        text.Append("source_guard NonFiniteGuard.cs 53\n");
        text.Append("rate_hz 11\n");
        text.Append("physics_rate_hz 0\n");
        text.Append("reads 2\n");
        text.Append("collision_steps ").Append(collisionSteps.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("gravity_z ").Append(F(gravityZ)).Append('\n');
        text.Append("linear_damping ").Append(F(damping)).Append('\n');
        text.Append("heartbeat ").Append(F(heartbeat)).Append('\n');
        text.Append("field_z ").Append(F(ResizeField)).Append('\n');
        foreach (string row in VerdictRows())
            text.Append(row).Append('\n');
        text.Append('\n');
        foreach (string line in lines)
            text.Append(line).Append('\n');
        return text.ToString();
    }

    static IEnumerable<string> VerdictRows()
    {
        (float X, float Y, float Z, string Name)[] rows =
        {
            (1f, 1f, 1f, "unit"),
            (0.008f, 0.008f, 1f, "flat"),
            (0.009f, 0.008f, 1f, "one-small"),
            (257f, 1f, 1f, "one-long"),
            (129f, 129f, 1f, "two-long"),
            (128f, 128f, 1f, "at-cap"),
            (100f, 100f, 100f, "cube"),
        };
        foreach ((float x, float y, float z, string name) in rows)
        {
            HalcyonPhysicalLimits.Verdict verdict = HalcyonPhysicalLimits.Check(x, y, z);
            yield return "check " + name + " x " + F(x) + " y " + F(y) + " z " + F(z) + " verdict " + verdict;
        }
    }

    static void RequireResize(List<string> lines, float gravityZ)
    {
        if (!float.IsFinite(gravityZ) || gravityZ >= 0f)
            throw new InvalidOperationException("resize gravity was " + F(gravityZ));
        string small0 = ResizeNeed(lines, "actor small step 0 ");
        string small1 = ResizeNeed(lines, "actor small step 1 ");
        string small2 = ResizeNeed(lines, "actor small step 2 ");
        string small3 = ResizeNeed(lines, "actor small step 3 ");
        if (Token(small0, "held") != "1" || Token(small0, "physical") != "1" || Token(small0, "motion") != "Kinematic")
            throw new InvalidOperationException("too-small box was not held " + small0);
        if (Token(small0, "pz") != Token(small1, "pz") || Token(small1, "held") != "1")
            throw new InvalidOperationException("held box moved " + small1);
        if (Token(small2, "held") != "0" || Token(small2, "physical") != "1" || Token(small2, "motion") != "Dynamic")
            throw new InvalidOperationException("a fitting resize did not release " + small2);
        if (Bits(Token(small3, "pz")) >= Bits(Token(small2, "pz")))
            throw new InvalidOperationException("released box did not fall " + small3);
        string wide = ResizeNeed(lines, "actor wide step 0 ");
        if (Token(wide, "held") != "1" || Token(wide, "physical") != "1" || Token(wide, "motion") != "Kinematic")
            throw new InvalidOperationException("too-large box was not held " + wide);
        string turned = ResizeNeed(lines, "actor turned step 0 ");
        if (Token(turned, "held") != "1" || Token(turned, "physical") != "1")
            throw new InvalidOperationException("rotated box was not held " + turned);
        string include = ResizeNeed(lines, "include ");
        if (Token(include, "verdict") != "TooLarge")
            throw new InvalidOperationException("rotated extent was " + include);
        if (Token(ResizeNeed(lines, "cost none "), "none") != F(0f))
            throw new InvalidOperationException("NONE cost was not 0");
        if (Token(ResizeNeed(lines, "link alone root "), "root") != "Ok")
            throw new InvalidOperationException("link root did not fit alone");
        if (Token(ResizeNeed(lines, "link alone child "), "child") != "Ok")
            throw new InvalidOperationException("link child did not fit alone");
        if (Token(ResizeNeed(lines, "link combined "), "combined") != "TooLarge")
            throw new InvalidOperationException("linked extent was not too large");
        string link0 = ResizeNeed(lines, "link actor root step 0 ");
        string link1 = ResizeNeed(lines, "link actor root step 1 ");
        string link2 = ResizeNeed(lines, "link actor root step 2 ");
        string link3 = ResizeNeed(lines, "link actor root step 3 ");
        if (Token(link0, "held") != "1" || Token(link0, "physical") != "1" || Token(link0, "motion") != "Kinematic")
            throw new InvalidOperationException("linked pair was not held " + link0);
        if (Token(link1, "held") != "1" || Token(link1, "handle") != Token(link2, "handle"))
            throw new InvalidOperationException("the fitting resize did not keep the held body " + link2);
        if (Token(link2, "held") != "0" || Token(link2, "physical") != "1" || Token(link2, "motion") != "Dynamic")
            throw new InvalidOperationException("a fitting child resize did not release " + link2);
        if (Bits(Token(link3, "pz")) >= Bits(Token(link2, "pz")))
            throw new InvalidOperationException("released linkset did not fall " + link3);
    }

    static string ExtentVerdict(Vector3 position, Quaternion rotation, Vector3 size)
    {
        var min = new Num.Vector3(float.PositiveInfinity);
        var max = new Num.Vector3(float.NegativeInfinity);
        var turn = new Num.Quaternion(rotation.X, rotation.Y, rotation.Z, rotation.W);
        HalcyonPhysicalLimits.Include(
            new Num.Vector3(position.X, position.Y, position.Z), turn, new Num.Vector3(size.X, size.Y, size.Z), ref min, ref max);
        Num.Vector3 extent = max - min;
        return HalcyonPhysicalLimits.Check(extent.X, extent.Y, extent.Z).ToString();
    }

    static string ExtentVerdictPair(
        Vector3 aPos, Quaternion aRot, Vector3 aSize, Vector3 bPos, Quaternion bRot, Vector3 bSize)
    {
        var min = new Num.Vector3(float.PositiveInfinity);
        var max = new Num.Vector3(float.NegativeInfinity);
        void One(Vector3 position, Quaternion rotation, Vector3 size)
        {
            var turn = new Num.Quaternion(rotation.X, rotation.Y, rotation.Z, rotation.W);
            HalcyonPhysicalLimits.Include(
                new Num.Vector3(position.X, position.Y, position.Z), turn, new Num.Vector3(size.X, size.Y, size.Z), ref min, ref max);
        }
        One(aPos, aRot, aSize);
        One(bPos, bRot, bSize);
        Num.Vector3 extent = max - min;
        return HalcyonPhysicalLimits.Check(extent.X, extent.Y, extent.Z).ToString();
    }

    static string ResizeNeed(List<string> lines, string prefix)
    {
        foreach (string line in lines)
        {
            if (line.StartsWith(prefix, StringComparison.Ordinal))
                return line;
        }
        throw new InvalidOperationException("missing " + prefix);
    }

    static void RecordIndependentHold(PhysicsActor actor, List<string> lines)
    {
        static string Components(object v) =>
            F(Component(v, "X")) + " " + F(Component(v, "Y")) + " " + F(Component(v, "Z"));

        void Snap(string phase)
        {
            object state = ToggleBodyState(actor);
            lines.Add("hold " + phase + " " + ResizeMotion(actor)
                + " linear " + Components(Member(state, "LinearVelocity"))
                + " angular " + Components(Member(state, "AngularVelocity")));
        }

        actor.Velocity = new Vector3(1f, -2f, 3f);
        actor.RotationalVelocity = new Vector3(-0.25f, 0.5f, 0.75f);
        actor.HoldStill();
        actor.Size = new Vector3(257f, 1f, 1f);
        actor.Size = Vector3.One;
        Snap("fitting");
        actor.IsPhysical = false;
        actor.IsPhysical = true;
        Snap("recreated");
        actor.HoldStill();
        actor.ReleaseHold();
        Snap("released");

        actor.HoldStill();
        actor.IsPhysical = false;
        actor.ReleaseHold();
        actor.HoldStill();
        actor.IsPhysical = true;
        Snap("releasedWhileStatic");
    }

    static string ResizeMotion(PhysicsActor actor)
    {
        object backend = Member(actor, "_backend");
        object body = Member(actor, "_body");
        object table = Member(backend, "_bodies");
        uint handle = ToggleHandle(actor);
        System.Reflection.MethodInfo tryGet = table.GetType().GetMethod("TryGet")
            ?? throw new InvalidOperationException("TryGet is missing");
        object[] args = { handle, null };
        if (tryGet.Invoke(table, args) is not bool found || !found || args[1] == null)
            throw new InvalidOperationException("resize body record is missing");
        return Member(args[1], "MotionType").ToString() ?? "";
    }
}

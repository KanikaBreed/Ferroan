// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The P3.7a cut box cast through JoltScene.RaycastWorld on the stock rate-0
// harness: the cast channel's hit and miss for a prim the analytic fast path
// refuses. Setup rez's one non-physical prim, CreateBox with ProfileBegin
// 9375 at the size and parameters fixtures/jolt-file/rings/cut-box.txt names,
// so CookPrimShape takes the mesher arm (JoltScene.cs 1217-1290) and
// CookMeshShapeCore cooks its static triangle mesh (1546-1722).
// The rings the mesher returns are that fixture's: a 2 x 3 x 4 box whose
// square profile is cut from 0.1875 to 1.0, which leaves an open arc of five
// vertices plus a centre. The solid is therefore the box **minus** the
// triangular prism bounded by the ring's last vertex (-1, -1.5), the centre
// and its first vertex (0.5, -1.5) - the hull cells the same parameters cook
// measure 7.5 and 12.0 and 19.5 together, the box's 24 less that prism's 4.5
// (fixtures/jolt-record/hull-cells.txt). That prism is the opening. It is open
// on the -Y face between x = -1 and x = 0.5 and at both caps, and walled on
// the two faces that run from its base corners to the centre axis.
// Three rays go through JoltScene.RaycastWorld (2274-2280): through the
// opening into the notch, which meets the wall the cut leaves; the control on
// the same face outside the hole, which meets the face itself; and along the
// extrusion axis through the void, which no cap covers and which misses. Two
// reads must match.

using System.Text;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Region.PhysicsModules.Jolt.Harness;
using OpenSim.Region.PhysicsModules.SharedBase;

namespace Ferroan.JoltConfigOracle;

static partial class RecordOracle
{
    /// <summary>`PrimitiveBaseShape.ProfileBegin` of the P3.7a cut box.</summary>
    const ushort CutProfileBegin = 9375;
    /// <summary>The fixture's size, metres. The part is over [`SMALL_MESH_SIDE`] on every side, so it is a mesh.</summary>
    static readonly Vector3 CutSize = new(2f, 3f, 4f);
    /// <summary>Where the scene rez's it. Its centre, so the prism spans Z 38 to 42 over the 25 m terrain.</summary>
    static readonly Vector3 CutPosition = new(64f, 64f, 40f);
    /// <summary>The part's local id, as `Scene.AddPrimShape` takes it.</summary>
    const uint CutLocalId = 7501u;
    /// <summary>The flat terrain height under it, metres.</summary>
    const float CutTerrain = 25f;
    /// <summary>How far south of the part's centre the two horizontal rays start. The part's -Y face is 1.5 m from its centre, so they start 4 m clear of it.</summary>
    const float CutRayStandOff = 5.5f;

    static string CutRayText()
    {
        string first = CaptureCutRay();
        string second = CaptureCutRay();
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("cut ray recording differed between two reads");
        return first;
    }

    static string CaptureCutRay()
    {
        // The opening's base runs from (-1, -1.5) to (0.5, -1.5) on the -Y
        // face. x = -0.25 is inside it and z = 0 is mid-height, so the cut ray
        // enters the notch and meets the wall from the last ring vertex to the
        // centre, whose line is y = 1.5x and so is at y = -0.375 there.
        // x = +0.75 is outside the hole, so the control meets the face itself.
        // The void ray runs along +Z, the extrusion axis, through (-0.25, -1),
        // which is inside the triangular prism and clear of both walls.
        var rays = new List<(string Name, Vector3 Origin, Vector3 Direction, float Length)>
        {
            ("cut", new Vector3(CutPosition.X - 0.25f, CutPosition.Y - CutRayStandOff, CutPosition.Z),
                new Vector3(0f, 1f, 0f), 2f * CutRayStandOff),
            ("face", new Vector3(CutPosition.X + 0.75f, CutPosition.Y - CutRayStandOff, CutPosition.Z),
                new Vector3(0f, 1f, 0f), 2f * CutRayStandOff),
            ("opening", new Vector3(CutPosition.X - 0.25f, CutPosition.Y - 1f, CutPosition.Z - 6f),
                new Vector3(0f, 0f, 1f), 12f),
        };
        var replies = new List<string>();
        var shapes = new List<string>();
        PhysicsActor actor = null;
        var scenario = new Scenario
        {
            Name = "cut-ray",
            DefaultDuration = _ => 2f / 11f,
            World = _ => (Enumerable.Repeat(CutTerrain, 256 * 256).ToArray(), 20f),
            Setup = run =>
            {
                if (run.Mesher == null)
                    throw new InvalidOperationException("the harness scene has no mesher");
                PrimitiveBaseShape pbs = PrimitiveBaseShape.CreateBox();
                pbs.ProfileBegin = CutProfileBegin;
                actor = run.AddPart(pbs, CutSize, CutPosition, Quaternion.Identity, false, CutLocalId);
                run.Actor = actor;
                run.ActorSize = CutSize;
                shapes.Add(string.Join(' ',
                    "shape cut-box",
                    "local", CutLocalId.ToString(System.Globalization.CultureInfo.InvariantCulture),
                    "profile_begin", CutProfileBegin.ToString(System.Globalization.CultureInfo.InvariantCulture),
                    "profile_end", pbs.ProfileEnd.ToString(System.Globalization.CultureInfo.InvariantCulture),
                    "path_begin", pbs.PathBegin.ToString(System.Globalization.CultureInfo.InvariantCulture),
                    "path_end", pbs.PathEnd.ToString(System.Globalization.CultureInfo.InvariantCulture),
                    "profile", ((byte)pbs.ProfileCurve).ToString(System.Globalization.CultureInfo.InvariantCulture),
                    "path", ((byte)pbs.PathCurve).ToString(System.Globalization.CultureInfo.InvariantCulture),
                    "hollow", pbs.ProfileHollow.ToString(System.Globalization.CultureInfo.InvariantCulture),
                    "sculpt", (pbs.SculptEntry ? 1 : 0).ToString(System.Globalization.CultureInfo.InvariantCulture),
                    "physical", "0",
                    "convex", "0",
                    "size", F(CutSize.X), F(CutSize.Y), F(CutSize.Z),
                    "pos", F(actor.Position.X), F(actor.Position.Y), F(actor.Position.Z)));
            },
            Input = run =>
            {
                if (run.Heartbeats != 1)
                    return;
                foreach (var ray in rays)
                {
                    // The cast channel's entry point: llCastRay's four-argument
                    // overload, one hit asked for, QueryFilter.Default.
                    List<ContactResult> hits =
                        run.PhysicsScene.RaycastWorld(ray.Origin, ray.Direction, ray.Length, 1);
                    // This channel exists for a hit through the cut and a miss
                    // through the opening. A scene with no mesher, or a cook
                    // that fell back to the bounding box, would turn the void
                    // into a face and answer the third ray a hit. Say so here
                    // rather than record it.
                    int want = ray.Name == "opening" ? 0 : 1;
                    if (hits.Count != want)
                    {
                        throw new InvalidOperationException(ray.Name + " ray answers "
                            + hits.Count.ToString(System.Globalization.CultureInfo.InvariantCulture)
                            + " hits, expected "
                            + want.ToString(System.Globalization.CultureInfo.InvariantCulture));
                    }
                    if (want != 0 && hits[0].ConsumerID != CutLocalId)
                    {
                        throw new InvalidOperationException(ray.Name + " ray hits "
                            + hits[0].ConsumerID.ToString(System.Globalization.CultureInfo.InvariantCulture)
                            + ", not the cut box");
                    }
                    replies.Add(ReplyText(ray.Name, hits));
                }
            },
        };
        Harness.Run(scenario, new HarnessOptions { RateHz = 11, PhysicsRateHz = 0, Duration = 2f / 11f, WarmUpStep = false });
        if (actor == null)
            throw new InvalidOperationException("the cut box was not rez'd");
        if (replies.Count != rays.Count)
            throw new InvalidOperationException("cut rays answered " + replies.Count.ToString(System.Globalization.CultureInfo.InvariantCulture));
        var text = new StringBuilder("format 1\n");
        text.Append("scenario cut-ray\n");
        text.Append("baseline ").Append(Baseline).Append('\n');
        text.Append("source JoltScene.cs 1217-1290 1546-1722 2274-2280\n");
        text.Append("rings Meshmerizer.cs 786-814 821-911\n");
        text.Append("cast JoltScene.RaycastWorld\n");
        text.Append("terrain ").Append(F(CutTerrain)).Append('\n');
        foreach (string line in shapes)
            text.Append(line).Append('\n');
        text.Append("actor cut-box pos ").Append(F(actor.Position.X)).Append(' ').Append(F(actor.Position.Y)).Append(' ').Append(F(actor.Position.Z)).Append('\n');
        foreach (var ray in rays)
            text.Append($"ray {ray.Name} origin {F(ray.Origin.X)} {F(ray.Origin.Y)} {F(ray.Origin.Z)} dir {F(ray.Direction.X)} {F(ray.Direction.Y)} {F(ray.Direction.Z)} len {F(ray.Length)}\n");
        foreach (string reply in replies)
            text.Append(reply).Append('\n');
        return text.ToString().Replace("\r\n", "\n");
    }

    /// <summary>One cast's answers, every `ContactResult` the scene returned in order.</summary>
    static string ReplyText(string name, List<ContactResult> hits)
    {
        var line = new StringBuilder($"reply {name} hits {hits.Count.ToString(System.Globalization.CultureInfo.InvariantCulture)}");
        foreach (ContactResult hit in hits)
        {
            line.Append(" consumer ").Append(hit.ConsumerID.ToString(System.Globalization.CultureInfo.InvariantCulture));
            line.Append(" pos ").Append(F(hit.Pos.X)).Append(' ').Append(F(hit.Pos.Y)).Append(' ').Append(F(hit.Pos.Z));
            line.Append(" normal ").Append(F(hit.Normal.X)).Append(' ').Append(F(hit.Normal.Y)).Append(' ').Append(F(hit.Normal.Z));
            line.Append(" depth ").Append(F(hit.Depth));
        }
        return line.ToString();
    }
}

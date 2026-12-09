// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// A physical linkset of two uncut boxes, recorded at the pin's 11 Hz
// heartbeat and 45 Hz physics rate on the deterministic linux-x64 joltc.
// The root is a 1 m cube of density 1000; the child is a 1 m cube of density
// 500, turned a quarter of a turn about Z and 1.5 m east of the root, added
// as a part of its own and linked a heartbeat later. The recording walks the
// row's whole close in one timeline:
//
// - the deferred weld (JoltPrim.cs 1991-2056): the child is added without a
//   link and with its own body, `link` marks the root dirty and changes
//   nothing this heartbeat (the state taken right after the call still shows
//   the child's body, the old counts and the root's own mass), and the next
//   Simulate's DrainDirtyLinksets welds it (JoltScene.cs 2768-2783): the
//   child's body is gone, the root's body is one dynamic compound, the shape
//   count carries the compound beside the two parts' own shapes, and the
//   body mass is the LinksetMass sum (JoltPrim.cs 1346-1352) while each part's
//   `Mass` stays its own (1228-1237).
// - distinct child transforms and unequal densities: the welded child's
//   Position and Orientation read back through SyncFromLink (1521-1546) at
//   the place the weld put it, turned, and the root's CenterOfMass is the
//   mass-weighted world position of the two parts (1453-1501) - 0.5 m east of
//   the root's centre for masses 10 and 5, and it stays there while the
//   linkset falls and turns. A ray queued the heartbeat after the weld names
//   the struck part on the compound (7451 on the root, 7452 on the child) and
//   a third ray meets the child only where its quarter turn puts its corner.
// - the spinning-child delink (DelinkSpinTests.cs 24-66): the root is given a
//   Z spin four heartbeats before the delink, and at the delink the recording
//   takes the root's velocity and spin and the child's offset from the root,
//   calls `delink` (JoltPrim.cs 2001-2020) and reads the part's velocity: the
//   root's plus the cross of the spin and the offset. The upstream assertions
//   are the row's and are checked here, so a recording never holds a delink
//   that proves nothing: the part is within 0.05 m/s of that sum and more
//   than 1 m/s away from the root's linear velocity alone, so neither a
//   stationary delink nor one that only took the root's velocity matches. The
//   child's own body is back at once, at the pose the root carried it, and the
//   root's compound is released at the next drain, where the counts and the
//   root's BodyMass (its own 10 again) follow.
// - physics cost is the shape count: LiveBodyCount and LiveShapeCount are
//   recorded at every state, so the weld's one compound shape and the delink's
//   release are numbers, not an impression.
//
// The lines: `shape` places a part as Setup leaves it, so each carries its own
// local as its `link`; `link <beat> <child> <root>` and `delink <beat> <child>`
// are the membership changes at the heartbeat that makes them; `state` is one
// part's actor readout and `counts` the two live counts; `carry` holds the
// delink's own numbers; `round`, `ray` and `reply` are the camera query.
//
// JoltPrim is internal at the pin, so BodyMass, BodyHandle and IsWeldedChild
// are read through reflection; every other actor property is public. Two reads
// must match. It writes fixtures/jolt-record/linkset.txt.
// The pinned checkout is not modified.

using System.Reflection;
using System.Text;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Region.PhysicsModules.Jolt.Backend;
using OpenSim.Region.PhysicsModules.Jolt.Harness;
using OpenSim.Region.PhysicsModules.SharedBase;

namespace Ferroan.JoltConfigOracle;

static partial class RecordOracle
{
    const uint WeldRoot = 7451u;
    const uint WeldChild = 7452u;
    const int WeldBeats = 16;
    const float WeldRootDensity = 1000f;
    const float WeldChildDensity = 500f;
    const int WeldLinkBeat = 1;
    const int WeldRayBeat = 2;
    const int WeldSpinBeat = 4;
    const int WeldDelinkBeat = 8;
    const int WeldSecondRayBeat = 9;
    const float WeldOffset = 1.5f;

    static readonly Vector3 WeldRootAt = new(128.5f, 64.5f, 40f);
    static readonly Vector3 WeldChildAt = new(130f, 64.5f, 40f);
    static readonly Vector3 WeldSize = new(1f, 1f, 1f);
    static readonly Quaternion WeldChildTurn = Quaternion.CreateFromEulers(0f, 0f, MathF.PI / 4f);
    static readonly Vector3 WeldSpin = new(0f, 0f, 2f);

    static string LinksetText()
    {
        string first = CaptureLinkset();
        string second = CaptureLinkset();
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("linkset recording differed between two reads");
        return first;
    }

    sealed class WeldRound
    {
        public int Beat;
        public readonly List<string> Rays = new();
        public readonly List<string> Replies = new();
    }

    static string CaptureLinkset()
    {
        // The lines of each beat in run order, and the two ray rounds with the
        // replies their Simulate produced.
        var beats = new List<string>[WeldBeats];
        for (int i = 0; i < beats.Length; i++)
            beats[i] = new List<string>();
        var rounds = new List<WeldRound>();
        WeldRound round = null;
        var actors = new Dictionary<uint, PhysicsActor>();

        void State(int beat, string name, uint local, PhysicsActor part)
        {
            bool body = BodyIsValid(part);
            Vector3 position = part.Position;
            Quaternion orientation = part.Orientation;
            var line = new StringBuilder();
            line.Append($"state {beat} {name} {local} body {(body ? 1 : 0)} welded {(IsWelded(part) ? 1 : 0)}");
            line.Append($" pos {F(position.X)} {F(position.Y)} {F(position.Z)}");
            line.Append($" rot {F(orientation.X)} {F(orientation.Y)} {F(orientation.Z)} {F(orientation.W)}");
            // Velocity and spin are read for every part, welded or not: the
            // getters answer the cache fields themselves (JoltPrim.cs
            // 1571-1573, 1594-1596), and the drain writes them from a part's
            // body every frame it has one (ApplyStepState, 720-721). A welded
            // child's line therefore carries the velocity it held when it was
            // welded, which is the readout the Rust side answers for the same
            // part.
            Vector3 velocity = part.Velocity;
            Vector3 spin = part.RotationalVelocity;
            line.Append($" vel {F(velocity.X)} {F(velocity.Y)} {F(velocity.Z)} ang {F(spin.X)} {F(spin.Y)} {F(spin.Z)}");
            line.Append($" mass {F(part.Mass)} bodymass {F(BodyMassOf(part))}");
            Vector3 com = part.CenterOfMass;
            line.Append($" com {F(com.X)} {F(com.Y)} {F(com.Z)}");
            beats[beat].Add(line.ToString());
        }

        void Counts(int beat, string name, Run run)
        {
            PhysicsCapacityStats stats = run.Capacity;
            beats[beat].Add($"counts {beat} {name} bodies {stats.LiveBodyCount} shapes {stats.LiveShapeCount}");
        }

        var scenario = new Scenario
        {
            Name = "linkset",
            DefaultDuration = _ => WeldBeats / 11f,
            World = _ => (Enumerable.Repeat(25f, 256 * 256).ToArray(), 20f),
            Setup = run =>
            {
                HoldCameraBudget(run.PhysicsScene);
                PhysicsActor root = run.AddPart(PrimitiveBaseShape.CreateBox(), WeldSize, WeldRootAt, Quaternion.Identity, true, WeldRoot);
                // The child joins as a part of its own, as core's AddPrimShape
                // makes it before the group links it; the harness links only
                // when AddPart is handed a root.
                PhysicsActor child = run.AddPart(PrimitiveBaseShape.CreateBox(), WeldSize, WeldChildAt, WeldChildTurn, true, WeldChild, null, WeldChildDensity);
                actors[WeldRoot] = root;
                actors[WeldChild] = child;
                run.Actor = root;
                run.ActorSize = WeldSize;
                State(0, "lone", WeldRoot, root);
                State(0, "lone", WeldChild, child);
                Counts(0, "lone", run);
            },
            Input = run =>
            {
                int beat = run.Heartbeats;
                if (beat >= WeldBeats)
                    return;
                PhysicsActor root = actors[WeldRoot];
                PhysicsActor child = actors[WeldChild];
                if (round is not null && beat > round.Beat)
                {
                    // Every ray of a round is answered in the Simulate right
                    // after the heartbeat that queued it.
                    RequireAnswered(round.Replies, round.Rays.Count);
                    round = null;
                }
                switch (beat)
                {
                    case 0:
                        // Setup recorded this beat's states before the first Simulate.
                        break;
                    case WeldLinkBeat:
                        State(beat, "lone-fall", WeldRoot, root);
                        State(beat, "lone-fall", WeldChild, child);
                        Counts(beat, "lone-fall", run);
                        // The membership change as its own line: the `shape`
                        // lines place each part as its own root, as Setup does,
                        // and this is when the child joins the root.
                        beats[beat].Add($"link {beat} {WeldChild} {WeldRoot}");
                        child.link(root);
                        // The deferral: link records the membership and marks
                        // the root dirty and welds nothing (JoltPrim.cs
                        // 2022-2042). This heartbeat's state still shows the
                        // child's own body and the old counts.
                        State(beat, "linked", WeldRoot, root);
                        State(beat, "linked", WeldChild, child);
                        Counts(beat, "linked", run);
                        break;
                    case WeldRayBeat:
                        State(beat, "welded", WeldRoot, root);
                        State(beat, "welded", WeldChild, child);
                        Counts(beat, "welded", run);
                        round = new WeldRound { Beat = beat };
                        rounds.Add(round);
                        Cast(run, round, "root", new Vector3(root.Position.X, root.Position.Y, root.Position.Z + 5f), 10f);
                        Vector3 at = child.Position;
                        Cast(run, round, "child", new Vector3(at.X, at.Y, at.Z + 5f), 10f);
                        // 0.6 m east of the child's centre: outside the unturned
                        // cube, whose face is at 0.5, and inside the turned one,
                        // whose corner reaches 0.707 along the diagonal.
                        Cast(run, round, "corner", new Vector3(at.X + 0.6f, at.Y, at.Z + 5f), 10f);
                        break;
                    case WeldSpinBeat:
                        State(beat, "welded-fall", WeldRoot, root);
                        State(beat, "welded-fall", WeldChild, child);
                        Counts(beat, "welded-fall", run);
                        beats[beat].Add($"spin {beat} {WeldRoot} {F(WeldSpin.X)} {F(WeldSpin.Y)} {F(WeldSpin.Z)}");
                        root.RotationalVelocity = WeldSpin;
                        break;
                    case WeldDelinkBeat:
                        State(beat, "welded-fall", WeldRoot, root);
                        State(beat, "welded-fall", WeldChild, child);
                        Counts(beat, "welded-fall", run);
                        Vector3 rootVelocity = root.Velocity;
                        Vector3 rootSpin = root.RotationalVelocity;
                        Vector3 offset = child.Position - root.Position;
                        beats[beat].Add($"delink {beat} {WeldChild}");
                        child.delink();
                        Vector3 partVelocity = child.Velocity;
                        beats[beat].Add($"carry {beat} rootvel {F(rootVelocity.X)} {F(rootVelocity.Y)} {F(rootVelocity.Z)} roots {F(rootSpin.X)} {F(rootSpin.Y)} {F(rootSpin.Z)} offset {F(offset.X)} {F(offset.Y)} {F(offset.Z)} partvel {F(partVelocity.X)} {F(partVelocity.Y)} {F(partVelocity.Z)}");
                        // DelinkSpinTests.cs 60-65: it was spinning, the offset
                        // is the part's, the part goes on at the root's
                        // velocity plus the spin's share at that offset, and
                        // that is more than the root's velocity alone.
                        if (!(rootSpin.Z > 1f))
                            throw new InvalidOperationException($"the linkset was not spinning ({rootSpin})");
                        if (MathF.Abs(offset.Length() - WeldOffset) > 0.1f)
                            throw new InvalidOperationException($"the part is not {WeldOffset} m from the root ({offset})");
                        Vector3 expected = rootVelocity + Vector3.Cross(rootSpin, offset);
                        if ((partVelocity - expected).Length() >= 0.05f)
                            throw new InvalidOperationException($"part velocity {partVelocity}, expected {expected}");
                        if ((partVelocity - rootVelocity).Length() <= 1f)
                            throw new InvalidOperationException("the part only took the root's linear velocity");
                        // The state right after the delink and before this
                        // heartbeat's drain: the child has its own body again
                        // and the root still holds the old compound.
                        State(beat, "delinked", WeldRoot, root);
                        State(beat, "delinked", WeldChild, child);
                        Counts(beat, "delinked", run);
                        break;
                    case WeldSecondRayBeat:
                        State(beat, "delinked-settled", WeldRoot, root);
                        State(beat, "delinked-settled", WeldChild, child);
                        Counts(beat, "delinked-settled", run);
                        round = new WeldRound { Beat = beat };
                        rounds.Add(round);
                        Cast(run, round, "root", new Vector3(root.Position.X, root.Position.Y, root.Position.Z + 5f), 10f);
                        Vector3 gone = child.Position;
                        Cast(run, round, "child", new Vector3(gone.X, gone.Y, gone.Z + 5f), 10f);
                        break;
                    default:
                        string name = beat < WeldDelinkBeat ? "welded-fall" : "after";
                        State(beat, name, WeldRoot, root);
                        State(beat, name, WeldChild, child);
                        Counts(beat, name, run);
                        break;
                }
            },
        };
        Harness.Run(scenario, new HarnessOptions { RateHz = 11, PhysicsRateHz = 45, Duration = WeldBeats / 11f, WarmUpStep = false });
        if (rounds.Count != 2)
            throw new InvalidOperationException("linkset rounds " + rounds.Count);
        foreach (WeldRound r in rounds)
            if (r.Replies.Count != r.Rays.Count)
                throw new InvalidOperationException($"linkset round {r.Beat} replied " + r.Replies.Count + " of " + r.Rays.Count);

        var text = new StringBuilder("format 1\n");
        text.Append("scenario linkset\n");
        text.Append("baseline ").Append(Baseline).Append('\n');
        text.Append("source JoltScene.cs 2752-2783 2796-2811\n");
        text.Append("prim JoltPrim.cs 531-657 1046-1075 1228-1237 1346-1352 1453-1546 1569-1605 1991-2056 2070-2131\n");
        text.Append("test DelinkSpinTests.cs 24-66 LinksetTests.cs 470-511 MassReadoutTests.cs 178-227\n");
        text.Append("terrain 41C80000\n");
        text.Append("rate_hz 11\n");
        text.Append("physics_rate_hz 45\n");
        text.Append("heartbeats ").Append(WeldBeats).Append('\n');
        text.Append($"shape {WeldRoot} size {F(WeldSize.X)} {F(WeldSize.Y)} {F(WeldSize.Z)} pos {F(WeldRootAt.X)} {F(WeldRootAt.Y)} {F(WeldRootAt.Z)} rot {F(0f)} {F(0f)} {F(0f)} {F(1f)} density {F(WeldRootDensity)} restitution {F(0.5f)} link {WeldRoot}\n");
        text.Append($"shape {WeldChild} size {F(WeldSize.X)} {F(WeldSize.Y)} {F(WeldSize.Z)} pos {F(WeldChildAt.X)} {F(WeldChildAt.Y)} {F(WeldChildAt.Z)} rot {F(WeldChildTurn.X)} {F(WeldChildTurn.Y)} {F(WeldChildTurn.Z)} {F(WeldChildTurn.W)} density {F(WeldChildDensity)} restitution {F(0.5f)} link {WeldChild}\n");
        foreach (string line in beats.SelectMany(list => list))
            text.Append(line).Append('\n');
        foreach (WeldRound r in rounds)
        {
            text.Append($"round {r.Beat}\n");
            foreach (string ray in r.Rays)
                text.Append(ray).Append('\n');
            foreach (string reply in r.Replies)
                text.Append(reply).Append('\n');
        }
        return text.ToString().Replace("\r\n", "\n");
    }

    // One ray straight down, queued through JoltScene.RaycastWorld
    // (2681-2690) and answered in DrainCameraRays at the top of the next
    // Simulate (2693-2705), before its steps.
    static void Cast(Run run, WeldRound round, string name, Vector3 origin, float length)
    {
        round.Rays.Add($"ray {name} origin {F(origin.X)} {F(origin.Y)} {F(origin.Z)} dir 00000000 00000000 BF800000 len {F(length)}");
        run.PhysicsScene.RaycastWorld(origin, new Vector3(0f, 0f, -1f), length, (hit, pos, id, depth, normal) =>
            round.Replies.Add($"reply {name} hit {(hit ? 1 : 0)} pos {F(pos.X)} {F(pos.Y)} {F(pos.Z)} id {id} depth {F(depth)} normal {F(normal.X)} {F(normal.Y)} {F(normal.Z)}"));
    }

    // JoltPrim is internal at the pin; BodyMass, BodyHandle and
    // IsWeldedChild are read through its runtime type. BodyId is public.
    static float BodyMassOf(PhysicsActor part)
    {
        PropertyInfo property = part.GetType().GetProperty("BodyMass", Inst)
            ?? throw new InvalidOperationException("JoltPrim has no BodyMass");
        return (float)property.GetValue(part)!;
    }

    static bool BodyIsValid(PhysicsActor part)
    {
        PropertyInfo property = part.GetType().GetProperty("BodyHandle", Inst)
            ?? throw new InvalidOperationException("JoltPrim has no BodyHandle");
        return property.GetValue(part) is BodyId id && id.IsValid;
    }

    static bool IsWelded(PhysicsActor part)
    {
        PropertyInfo property = part.GetType().GetProperty("IsWeldedChild", Inst)
            ?? throw new InvalidOperationException("JoltPrim has no IsWeldedChild");
        return (bool)property.GetValue(part)!;
    }
}
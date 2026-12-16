// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// lookat.txt: Q467's llLookAt, llStopLookAt, llRotLookAt and llTargetOmega
// recording (the P4.G8.4 Look-at and target omega row), four sections over the
// pin's four part states the calls read, one harness each:
//
// - nonphysical-root: solo prims without the Physics flag. llLookAt levels the
//   levelling rotation from the group position (LSLSystemAPI.cs 11266-11300)
//   and hands it to llRotLookAt, whose non-physical branch stops any running
//   look-at and then, at LinkNum < 2 (the root: 0 solo, 1 linked -
//   SceneObjectGroup.cs SetRootPart 2898 and AddPart 2907-2917), writes the
//   root's rotation through the gated, normalized UpdateRotation
//   (SceneObjectPart.cs 5188-5199, the RotationOffset setter 1011-1042). The
//   group position read is the root part's GroupPosition getter
//   (SceneObjectPart.cs 873-884), which on a root holding an actor reports
//   the actor's position and clobbers the stored one with it - the harness's
//   inert actor answers Vector3.Zero - so every levelling in the sections
//   whose roots hold the null actor ran from the origin, and only the
//   actor-less phantom roots level from the prim the writer stood them at.
//   The cases: the north and the two up/down levellings - tilted from the
//   origin this section levels from, so the kept-left branch
//   (LSLSystemAPI.cs 11282-11289) belongs to the phantom section's straight
//   levellings and not to these - the two near-position cases, inside 0.01 of
//   the prim as the writer stood it (LengthSquared < 0.0001, the refusal at
//   11276-11277) and just over that bound, which the origin-based from never
//   refused and both record the origin levelling they wrote; a target 2^60 out
//   (the normalize divide at the far edge), a direct
//   llRotLookAt write, and the omega cases: the basic spin, the axis left
//   unnormalized (11218-11226), gain 0 stopping a set spin, a negative spin
//   rate, and a NaN and an infinite axis - each through the setter's
//   IsNanOrInfinity guard to zero (1110-1113). llStopLookAt on a non-physical
//   root is the no-op: the part's switch-off zeroes the spin only while the
//   look-at is active (SceneObjectPart.cs 3377-3394), and the non-physical
//   branch never arms it.
// - physical-root: solo prims with PrimFlags.Physics, the flag added after the
//   add as the speed set's parts take it - the scene never sees the part as
//   physical at add time. The branch llRotLookAt takes on UsesPhysics
//   (SceneObjectGroup.cs 510-514, LSLSystemAPI.cs 11311-11316) arms the root's
//   APID fields through group and part RotLookAt (3808-3832, 3329-3359): the
//   target, strength and damping written unconditionally, a strength at or
//   below zero warning without activating (and without lowering what stands),
//   and no rotation write at all. llTargetOmega on these prims still takes the
//   else branch: the actor the harness part holds is the null-backend
//   NullPhysicsActor, whose IsPhysical is false (PhysicsActor.cs 783-787), so
//   the physical branch (`axis * (spinrate * gain)`, 11222) is unreachable
//   in every recording here - the gain of 0.5 on a physical-flagged prim
//   records as the unmultiplied axis times the spin rate. llStopLookAt after
//   an arm and a spin is the one place the zeroing fires: APIDActive, the
//   switched-off release always answering false (3389-3394, ReleaseRotationTarget
//   5783-5795 - no per-frame pump gives the actor a target this turn) and no
//   rotate-drag holding the spin (IsSpinning false, RecordScriptOmega 5165-5177
//   returns m_spinning), so the armed part's angular velocity is set to zero
//   directly - the setter, not the apply: no terse update and no group-changed
//   mark ride along (1108-1120) - and the APID fields stand as written.
// - phantom-root: solo prims whose Phantom flag lands before the add, so the
//   part's creation-time physics apply (SceneObjectPart.cs 2335-2367) takes the
//   else branch and the part holds no actor at all. These are the only roots
//   whose rotation reads back clean: the RotationOffset getter (999-1009)
//   refreshes the stored offset from the actor on every read of a root that
//   holds one, and the null actor answers Identity - on an actor-bearing root
//   the second and later levellings of one script would level from an identity
//   the getter just wrote over the stored rotation, while a root with no actor
//   reads and keeps what the write stored. The chain here levels north and
//   then down, the second call's kept-left branch turning on the first call's
//   stored result (UnitY times it, flipped for the downward up axis,
//   LSLSystemAPI.cs 11282-11289), and the single down levelling turns on the
//   built Z90 rotation. The omega case runs actor-less: the setter's actor
//   branch (1115-1119) is skipped and the getter (1099-1107) answers the copy.
// - linkset: a root and a child per part, the script in the child (link 2, so
//   llRotLookAt's else writes the child's own rotation, LSLSystemAPI.cs
//   11317-11326; LinkNum 1 and 2 asserted as the link set makes them,
//   SceneObjectGroup.cs 2907-2917). llLookAt in the child levels from the
//   group position (the root's, 931-934 - the null actor's origin here, the
//   root holding an actor) and from the group rotation - the
//   root's RotationOffset, whose getter clobbers as above; the roots here are
//   built at the identity, so the clobber and the stored rotation are the same
//   value and the Ferroan compare (which has no actor to read over) sees the
//   same levelling. The child's rotation write reaches the setter's child
//   branch (1028-1034), whose GetWorldRotation (2760-2764) reads the root's
//   RotationOffset - the clobber again, invisible at the identity. The omega
//   case: RecordScriptOmega answers false for a non-root (5166-5167), so the
//   child's spin stores on the child and the root's stands at zero - the row's
//   "the prim the script names spins" (11211-11214).
//
// The state lines are read off the parts the scene holds, not off the script:
// LSL reads no angular velocity and no look-at back (PRIM_OMEGA's read
// answers the inputs last set, LSLSystemAPI.cs 9266-9275, not the spin that
// resulted). The rotation is the stored offset read by reflection - the public
// getter would answer the actor's identity on an actor-bearing root (999-1009)
// - and the omega and the look-at fields through the public getters the actor
// cannot refresh (IsPhysical false everywhere, or no actor): every float as
// its exact bits, the comparison surface down to the last ulp the levelling's
// normalize and the setter's guard turn. Each script says its one marker line
// on channel 0 after its calls; the run fails loudly unless every script
// settled Waiting on exactly its marker.
//
// Every harness stands the pin's Jolt module up the way the speed set does -
// a real JoltScene with the backend null, before the parts are added, so no
// native loads and AddPrimShape answers PhysicsActor.Null inertly
// (JoltScene.cs 1257-1262) - and the actor lines record the type each part
// holds: NullPhysicsActor on the flagged and plain roots, none on the phantom.
//
// The Rust compare in crates/ferroan-scene/src/frame/tests/lookat_replay.rs
// replays every section on the Ferroan frame through the region-start path and
// reads the part states back through the frame's test request, comparing the
// same bits.

namespace Ferroan.ScriptOracle;

internal static partial class Program
{
    private sealed class LookAtSet : RecordingSet
    {
        public override string Name => "lookat";

        public override string Record(string revision, bool yengine) => RunLookAt(revision, yengine);

        public override IEnumerable<(string Name, string Text)> Inputs
        {
            get
            {
                // The cast the chain needs: Concat binds to the left operand's
                // element type, and the linkset's parts are a second record.
                IEnumerable<ILookAtPart> parts = LookAtNonPhysical;
                parts = parts.Concat(LookAtPhysical).Concat(LookAtPhantom).Concat(LookAtLinks);
                return parts.Select(p => ($"lookat-{p.Key}.lsl", ScriptOf(p.Calls, p.Key))).ToList();
            }
        }
    }

    // ── The parts ─────────────────────────────────────────────────────────────

    /// <summary>
    /// What the inputs enumeration needs of a part: the key the marker and the
    /// script's file name carry, and the calls the script makes.
    /// </summary>
    private interface ILookAtPart
    {
        string Key { get; }
        string[] Calls { get; }
    }

    /// <summary>
    /// One solo part of a section: the key the script says, the part's UUID,
    /// the rotation it is built at, whether the Physics flag lands after the
    /// add, whether the Phantom flag lands before it, and the calls the script
    /// makes before its marker.
    /// </summary>
    private sealed record LookAtSolo(string Key, string Uuid, Quaternion Built, bool Physical, bool Phantom, string[] Calls) : ILookAtPart;

    /// <summary>One linkset part: the key, the root's and the child's UUIDs, and the child script's calls.</summary>
    private sealed record LookAtLink(string Key, string RootUuid, string ChildUuid, string[] Calls) : ILookAtPart;

    // The quarter-turn rotation literals the scripts carry, as the nearest
    // float to the square root of one half: 0x3F3504F3 in both components.
    // Prefixed like the position literals below: every Sets file is part of
    // the one Program class, so a bare name collides across files (Rot.cs
    // carries its own X90 at a different spelling, and CS0102 broke the
    // whole-tool build the set-limited generate runs never compiled).
    private const string LookAtZ90 = "<0.0, 0.0, 0.7071067811865476, 0.7071067811865476>";
    private const string LookAtX90 = "<0.7071067811865476, 0.0, 0.0, 0.7071067811865476>";
    private static readonly Quaternion LookAtZ90Quat = new(0f, 0f, 0.7071067811865476f, 0.7071067811865476f);

    // The prim the writer stands the parts at (Program.cs PrimAt): 12.5, 40,
    // 23. Only the actor-less phantom roots level from it - on a root holding
    // an actor the GroupPosition getter (SceneObjectPart.cs 873-884) reports
    // the actor's position and clobbers the stored one with it, and the
    // harness's inert actor answers Vector3.Zero, so the other sections'
    // levellings ran from the origin.
    private static string LookAtNorth => "<12.5, 50.0, 23.0>";
    private static string LookAtDown => "<12.5, 40.0, 13.0>";
    private static string LookAtUp => "<12.5, 40.0, 33.0>";

    // The UUIDs of the recording's parts, distinct per part and per section:
    // the 4670 prefix this item's block carries, the parts at 0001-0016 and
    // the linksets' roots and children at 0021-0026. The replay test holds the
    // same values.
    private static LookAtSolo[] LookAtNonPhysical => new LookAtSolo[]
    {
        new("la-north", "00000000-0000-0000-0000-000046700001", Quaternion.Identity, false, false,
            new[] { $"llLookAt({LookAtNorth}, 1.0, 0.1);" }),
        new("la-down", "00000000-0000-0000-0000-000046700002", Quaternion.Identity, false, false,
            new[] { $"llLookAt({LookAtDown}, 1.0, 0.1);" }),
        new("la-up", "00000000-0000-0000-0000-000046700003", Quaternion.Identity, false, false,
            new[] { $"llLookAt({LookAtUp}, 1.0, 0.1);" }),
        // Inside 0.01 of the prim the writer stood it at - but the levellings
        // here read the origin the null actor reports, and the target is 40+
        // away from it, so the refusal (LSLSystemAPI.cs 11276-11277) never
        // fired: the recording carries the origin levelling this wrote.
        new("la-eps", "00000000-0000-0000-0000-000046700004", Quaternion.Identity, false, false,
            new[] { "llLookAt(<12.5, 40.005, 23.0>, 1.0, 0.1);" }),
        // The same target 0.015 further out: from the origin the two eps
        // cases level toward nearly the same direction, and the recording
        // carries the pair the refusal never fired on.
        new("la-eps-edge", "00000000-0000-0000-0000-000046700005", Quaternion.Identity, false, false,
            new[] { "llLookAt(<12.5, 40.02, 23.0>, 1.0, 0.1);" }),
        // 2^60 out on x: the normalize divide at the far edge, exact in binary
        // at every step — the squared length 2^120 (near 1.3e36) is finite in a
        // float, and 2^60 over 2^60 is 1. Farther the square overflows: the
        // probe's 1e20 case (square 1e40, infinite in a float) answers identity.
        new("la-far", "00000000-0000-0000-0000-000046700006", Quaternion.Identity, false, false,
            new[] { "llLookAt(<1152921504606846976.0, 40.0, 23.0>, 1.0, 0.1);" }),
        // The direct llRotLookAt write on a non-physical root: the root's own
        // rotation, normalized, and no look-at armed.
        new("rl-rot", "00000000-0000-0000-0000-000046700007", Quaternion.Identity, false, false,
            new[] { $"llRotLookAt({LookAtZ90}, 1.0, 0.1);" }),
        // The stop on a non-physical root: nothing was armed, so the spin the
        // omega set stands - the zeroing belongs to the active case alone.
        new("stop-noop", "00000000-0000-0000-0000-000046700008", Quaternion.Identity, false, false,
            new[] { "llTargetOmega(<0.0, 0.0, 1.0>, 2.0, 1.0);", "llStopLookAt();" }),
        // The else branch (11225-11227): the axis times the spin rate, the gain
        // of 1 leaving the axis as it stands.
        new("om-basic", "00000000-0000-0000-0000-000046700009", Quaternion.Identity, false, false,
            new[] { "llTargetOmega(<0.0, 0.0, 1.0>, 2.0, 1.0);" }),
        // The axis is not normalized (11211-11214): 2 times 1.5 is 3 on z.
        new("om-nonunit", "00000000-0000-0000-0000-00004670000A", Quaternion.Identity, false, false,
            new[] { "llTargetOmega(<0.0, 0.0, 2.0>, 1.5, 1.0);" }),
        // A set spin stopped by the gain of 0: the final zero is the stop, not
        // a product (an implementation ignoring the gain answers <3,0,0>).
        new("om-gain0", "00000000-0000-0000-0000-00004670000B", Quaternion.Identity, false, false,
            new[] { "llTargetOmega(<1.0, 0.0, 0.0>, 3.0, 1.0);", "llTargetOmega(<1.0, 0.0, 0.0>, 3.0, 0.0);" }),
        new("om-neg", "00000000-0000-0000-0000-00004670000C", Quaternion.Identity, false, false,
            new[] { "llTargetOmega(<0.0, 0.0, 1.0>, -2.0, 1.0);" }),
        // The NaN and the infinite axis, made at run time as the scale set's
        // cases are (TB253: a folded constant would not be the value the calls
        // see): the setter's IsNanOrInfinity guard (Util.cs 673, 1110-1113)
        // answers zero for both.
        new("om-nan", "00000000-0000-0000-0000-00004670000D", Quaternion.Identity, false, false,
            new[] { "llTargetOmega(<llSqrt(-1.0), 0.0, 0.0>, 1.0, 1.0);" }),
        new("om-inf", "00000000-0000-0000-0000-00004670000E", Quaternion.Identity, false, false,
            new[] { "llTargetOmega(<llPow(0.0, -1.0), 0.0, 0.0>, 2.0, 1.0);" }),
    };

    private static LookAtSolo[] LookAtPhysical => new LookAtSolo[]
    {
        // The arm: the fields as written, the flag on, and no rotation write -
        // the physical branch never touches the offset (3329-3359).
        new("ph-arm", "00000000-0000-0000-0000-00004670000F", Quaternion.Identity, true, false,
            new[] { $"llRotLookAt({LookAtZ90}, 1.5, 0.25);" }),
        // The re-arm at a strength of 0: the fields take the second call's
        // values and the active flag stays on - the strength test answers
        // before the flag is set, and nothing lowers what stands (3345-3355).
        new("ph-weak", "00000000-0000-0000-0000-000046700010", Quaternion.Identity, true, false,
            new[] { $"llRotLookAt({LookAtX90}, 1.0, 1.0);", $"llRotLookAt({LookAtZ90}, 0.0, 0.5);" }),
        // The omega on a physical-flagged prim: the inert actor's IsPhysical is
        // false, so the else branch answers and the gain of 0.5 is not applied.
        new("ph-om", "00000000-0000-0000-0000-000046700011", Quaternion.Identity, true, false,
            new[] { "llTargetOmega(<0.0, 0.0, 1.0>, 2.0, 0.5);" }),
        // The stop that zeroes: armed, spun, then stopped - the spin goes to
        // zero through the setter, the flag goes off, the fields stand.
        new("ph-stop", "00000000-0000-0000-0000-000046700012", Quaternion.Identity, true, false,
            new[]
            {
                $"llRotLookAt({LookAtZ90}, 1.0, 0.25);",
                "llTargetOmega(<0.0, 0.0, 1.0>, 2.0, 1.0);",
                "llStopLookAt();",
            }),
        // The physical branch leaves the rotation alone: the part is built at
        // the Z90 and the levelling target answers nowhere in the offset.
        new("ph-rot", "00000000-0000-0000-0000-000046700013", LookAtZ90Quat, true, false,
            new[] { "llRotLookAt(<1.0, 0.0, 0.0, 0.0>, 1.0, 1.0);" }),
    };

    // Built at the Z90 so the levellings have a turned current to level from:
    // with no actor these are the only roots whose stored offset reads back.
    private static LookAtSolo[] LookAtPhantom => new LookAtSolo[]
    {
        // The chain: north first (the left axis off the target alone), then
        // down - the kept-left branch turns on the first call's stored result.
        new("ph-la-chain", "00000000-0000-0000-0000-000046700014", LookAtZ90Quat, false, true,
            new[] { $"llLookAt({LookAtNorth}, 1.0, 0.1);", $"llLookAt({LookAtDown}, 1.0, 0.1);" }),
        // The single down levelling from the built Z90: the kept left axis is
        // the unit Y turned by it, flipped for the downward up axis.
        new("ph-la-down", "00000000-0000-0000-0000-000046700015", LookAtZ90Quat, false, true,
            new[] { $"llLookAt({LookAtDown}, 1.0, 0.1);" }),
        // The omega with no actor at all: the setter's and the getter's actor
        // branches both skip, and the copy carries the spin. The key carries
        // the section's own prefix: the physical section's omega case is
        // `ph-om`, and two inputs of one set never share a file name.
        new("pm-om", "00000000-0000-0000-0000-000046700016", LookAtZ90Quat, false, true,
            new[] { "llTargetOmega(<1.0, 0.0, 0.0>, 2.5, 1.0);" }),
    };

    private static LookAtLink[] LookAtLinks => new LookAtLink[]
    {
        new("ls-rot", "00000000-0000-0000-0000-000046700021", "00000000-0000-0000-0000-000046700022",
            new[] { $"llRotLookAt({LookAtZ90}, 1.0, 0.1);" }),
        new("ls-omega", "00000000-0000-0000-0000-000046700023", "00000000-0000-0000-0000-000046700024",
            new[] { "llTargetOmega(<0.0, 0.0, 1.0>, 2.0, 1.0);" }),
        new("ls-lookat", "00000000-0000-0000-0000-000046700025", "00000000-0000-0000-0000-000046700026",
            new[] { $"llLookAt({LookAtNorth}, 1.0, 0.1);" }),
    };

    // ── The scripts ───────────────────────────────────────────────────────────

    /// <summary>One part's script: its calls in order, then its marker line.</summary>
    private static string ScriptOf(string[] calls, string key)
    {
        var sb = new StringBuilder();
        sb.Append("default\n{\n    state_entry()\n    {\n");
        foreach (var call in calls)
        {
            sb.Append("        ").Append(call).Append('\n');
        }
        sb.Append("        llSay(0, \"").Append(key).Append("\");\n    }\n}\n");
        return sb.ToString();
    }

    // ── The run ───────────────────────────────────────────────────────────────

    private static string RunLookAt(string revision, bool yengine)
    {
        var sb = new StringBuilder();
        Line(sb, "pin " + revision);
        RunSoloSection(sb, yengine, "nonphysical-root", LookAtNonPhysical);
        RunSoloSection(sb, yengine, "physical-root", LookAtPhysical);
        RunSoloSection(sb, yengine, "phantom-root", LookAtPhantom);
        RunLinkSection(sb, yengine, "linkset", LookAtLinks);
        return sb.ToString();
    }

    /// <summary>
    /// A harness for the look-at sections: the chat throttle's config and the
    /// ChatModule that records every llSay, then the pin's Jolt module with the
    /// backend null, before the parts are added (the speed set's order): no
    /// native loads, and AddPrimShape answers PhysicsActor.Null inertly
    /// (JoltScene.cs 1257-1262).
    /// </summary>
    private static SchedulerHarness LookAtHarness(bool yengine)
    {
        var h = new SchedulerHarness(cfg => cfg.AddConfig("Chat"), withYEngine: yengine);
        RequireEngines(h, yengine);
        SceneHelpers.SetupSceneModules(h.Scene, h.Config, new ChatModule());
        var jolt = new OpenSim.Region.PhysicsModules.Jolt.JoltScene();
        var backend = new OpenSim.Region.PhysicsModules.Jolt.Backend.JoltPhysicsBackend();
        var baseType = typeof(OpenSim.Region.PhysicsModules.SharedBase.PhysicsScene);
        baseType.GetProperty("EngineType")!.GetSetMethod(true)!.Invoke(jolt, new object[] { jolt.Name });
        baseType.GetProperty("EngineName")!.GetSetMethod(true)!
            .Invoke(jolt, new object[] { backend.Name + " " + backend.Version });
        h.Scene.PhysicsScene = jolt;
        return h;
    }

    /// <summary>
    /// One solo section: every part added, flagged as the part names, its
    /// script rezzed and pumped as a group tap (EventTap.PumpGroupUntil - one
    /// tap per script so no item's events run unwrapped), and the part's state
    /// written after it settled.
    /// </summary>
    private static void RunSoloSection(
        StringBuilder sb, bool yengine, string name, LookAtSolo[] parts)
    {
        using var h = LookAtHarness(yengine);
        Line(sb, "section " + name);
        Line(sb, "engine " + h.Engine.Name);
        Line(sb, "physics JoltScene");
        var taps = new List<EventTap>();
        int saidSoFar = 0;
        foreach (var part in parts)
        {
            saidSoFar++;
            var p = new SceneObjectPart(Owner, PrimitiveBaseShape.Default, Vector3.Zero, part.Built, Vector3.Zero)
            {
                Name = PrimName,
                UUID = new UUID(part.Uuid),
                Scale = Vector3.One,
            };
            if (part.Phantom)
            {
                // Before the add, so the creation-time physics apply (SceneObjectPart.cs
                // 2356-2367) takes the else branch and the part holds no actor.
                p.Flags = PrimFlags.Phantom;
            }
            var group = new SceneObjectGroup(p);
            h.Scene.AddNewSceneObject(group, false);
            group.AbsolutePosition = PrimAt;
            if (part.Physical)
            {
                p.AddFlag(PrimFlags.Physics);
            }
            string script = ScriptOf(part.Calls, part.Key);
            UUID item = h.RezScriptInto(p, script);
            var tap = new EventTap(h, item);
            taps.Add(tap);
            int expected = saidSoFar;
            if (!tap.PumpGroupUntil(taps,
                    () => h.SaidOn.Count >= expected && h.RunStateOf(item) == "Waiting", Cap))
                throw new InvalidOperationException(
                    "the " + part.Key + " script did not say its marker: " + h.Diagnose(item));
            tap.PumpGroupFor(taps, TimeSpan.FromMilliseconds(500));
            if (h.RunStateOf(item) != "Waiting")
                throw new InvalidOperationException("the " + part.Key + " script is " + h.RunStateOf(item));
            Line(sb, "part " + part.Key + " root " + p.UUID);
            Line(sb, "flags root " + LookAtFlagText(p));
            Line(sb, "actor root " + LookAtActorText(p));
            Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(script))));
            WriteLookAtSaid(sb, h, part.Key);
            Line(sb, "rot root " + LookAtRotHex(p));
            Line(sb, "omega root " + LookAtVecHex(p.AngularVelocity));
            Line(sb, "lookat root " + LookAtArmText(p));
            Line(sb, "queue " + tap.Queue().Count);
            Line(sb, "run-state " + h.RunStateOf(item));
        }
        if (h.SaidOn.Count != parts.Length)
            throw new InvalidOperationException($"the {name} section said {h.SaidOn.Count} lines, not {parts.Length}");
    }

    /// <summary>
    /// The linkset section: one root and one child per part, linked as the
    /// region links them (root link 1, child link 2, asserted as the link set
    /// makes them), the script in the child, and both parts' states written.
    /// </summary>
    private static void RunLinkSection(
        StringBuilder sb, bool yengine, string name, LookAtLink[] links)
    {
        using var h = LookAtHarness(yengine);
        Line(sb, "section " + name);
        Line(sb, "engine " + h.Engine.Name);
        Line(sb, "physics JoltScene");
        var taps = new List<EventTap>();
        int saidSoFar = 0;
        foreach (var link in links)
        {
            saidSoFar++;
            var root = new SceneObjectPart(Owner, PrimitiveBaseShape.Default, Vector3.Zero, Quaternion.Identity, Vector3.Zero)
            {
                Name = PrimName,
                UUID = new UUID(link.RootUuid),
                Scale = Vector3.One,
            };
            var rootGroup = new SceneObjectGroup(root);
            h.Scene.AddNewSceneObject(rootGroup, false);
            rootGroup.AbsolutePosition = PrimAt;
            var child = new SceneObjectPart(Owner, PrimitiveBaseShape.Default, Vector3.Zero, Quaternion.Identity, Vector3.Zero)
            {
                Name = "Child",
                UUID = new UUID(link.ChildUuid),
                Scale = Vector3.One,
            };
            var childGroup = new SceneObjectGroup(child);
            h.Scene.AddNewSceneObject(childGroup, false);
            childGroup.AbsolutePosition = new Vector3(PrimAt.X, PrimAt.Y + 0.5f, PrimAt.Z);
            rootGroup.LinkToGroup(childGroup);
            Require(rootGroup.PrimCount == 2 && rootGroup.RootPart == root
                    && child.ParentGroup == rootGroup && root.LinkNum == 1 && child.LinkNum == 2,
                "the linkset is not two prims at links 1 and 2: " + rootGroup.PrimCount
                + " prims, root link " + root.LinkNum + ", child link " + child.LinkNum);
            string script = ScriptOf(link.Calls, link.Key);
            UUID item = h.RezScriptInto(child, script);
            var tap = new EventTap(h, item);
            taps.Add(tap);
            int expected = saidSoFar;
            if (!tap.PumpGroupUntil(taps,
                    () => h.SaidOn.Count >= expected && h.RunStateOf(item) == "Waiting", Cap))
                throw new InvalidOperationException(
                    "the " + link.Key + " script did not say its marker: " + h.Diagnose(item));
            tap.PumpGroupFor(taps, TimeSpan.FromMilliseconds(500));
            if (h.RunStateOf(item) != "Waiting")
                throw new InvalidOperationException("the " + link.Key + " script is " + h.RunStateOf(item));
            Line(sb, "part " + link.Key + " root " + root.UUID + " child " + child.UUID);
            Line(sb, "flags root " + LookAtFlagText(root));
            Line(sb, "flags child " + LookAtFlagText(child));
            Line(sb, "actor root " + LookAtActorText(root));
            Line(sb, "actor child " + LookAtActorText(child));
            Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(script))));
            WriteLookAtSaid(sb, h, link.Key);
            Line(sb, "rot root " + LookAtRotHex(root));
            Line(sb, "rot child " + LookAtRotHex(child));
            Line(sb, "omega root " + LookAtVecHex(root.AngularVelocity));
            Line(sb, "omega child " + LookAtVecHex(child.AngularVelocity));
            Line(sb, "lookat root " + LookAtArmText(root));
            Line(sb, "lookat child " + LookAtArmText(child));
            Line(sb, "queue " + tap.Queue().Count);
            Line(sb, "run-state " + h.RunStateOf(item));
        }
        if (h.SaidOn.Count != links.Length)
            throw new InvalidOperationException($"the {name} section said {h.SaidOn.Count} lines, not {links.Length}");
    }

    /// <summary>The one line the part's script said, on channel 0, as hex.</summary>
    private static void WriteLookAtSaid(StringBuilder sb, SchedulerHarness h, string key)
    {
        var mine = h.SaidOn.Where(s => s.Message == key).ToArray();
        if (mine.Length != 1)
            throw new InvalidOperationException($"the {key} script said {mine.Length} marker lines, not 1");
        foreach (var (channel, message) in mine)
        {
            if (channel != 0)
                throw new InvalidOperationException("the " + key + " script said on channel " + channel);
            Line(sb, "said 0 " + Hex(Encoding.UTF8.GetBytes(message)));
        }
    }

    // ── The state readers ─────────────────────────────────────────────────────

    /// <summary>
    /// The part's three flag bits as the recording's flags lines carry them,
    /// the speed set's fields: the Physics flag llRotLookAt's branch reads, the
    /// Phantom flag that decides whether the part holds an actor, and the
    /// volume-detect bit the physics apply also tests.
    /// </summary>
    private static string LookAtFlagText(SceneObjectPart part)
        => "physics=" + ((part.Flags & PrimFlags.Physics) != 0 ? 1 : 0)
         + " phantom=" + ((part.Flags & PrimFlags.Phantom) != 0 ? 1 : 0)
         + " volume=" + (part.VolumeDetectActive ? 1 : 0);

    /// <summary>The part's actor as the recording's actor lines carry it: the runtime type's name, or `none`.</summary>
    private static string LookAtActorText(SceneObjectPart part)
        => part.PhysActor is null ? "none" : part.PhysActor.GetType().Name;

    // The stored rotation offset, read by reflection: the public getter
    // refreshes a root's offset from the actor it holds (SceneObjectPart.cs
    // 999-1009), and the null actor answers the identity - the field is the
    // value the write stored and the update would carry.
    private static readonly FieldInfo LookAtRotField =
        typeof(SceneObjectPart).GetField("m_rotationOffset", BindingFlags.NonPublic | BindingFlags.Instance)!;

    private static string LookAtRotHex(SceneObjectPart part)
        => LookAtQuatHex((Quaternion)LookAtRotField.GetValue(part)!);

    /// <summary>
    /// The part's look-at fields as the recording's lookat lines carry them,
    /// through the pin's public read (770-776): its answer is the active flag
    /// itself, so `active=false` is the not-armed state the line records, not a
    /// failure.
    /// </summary>
    private static string LookAtArmText(SceneObjectPart part)
    {
        bool active = part.TryGetLookAt(out Quaternion target, out float strength, out float damping);
        return "active=" + (active ? "true" : "false")
            + " target=" + LookAtQuatHex(target)
            + " strength=" + LookAtFloatHex(strength)
            + " damping=" + LookAtFloatHex(damping);
    }

    private static string LookAtQuatHex(Quaternion q)
        => string.Join(' ', new[] { q.X, q.Y, q.Z, q.W }.Select(LookAtFloatHex));

    private static string LookAtVecHex(Vector3 v)
        => string.Join(' ', new[] { v.X, v.Y, v.Z }.Select(LookAtFloatHex));

    /// <summary>One float as its exact bits: four little-endian bytes, lowercase hex.</summary>
    private static string LookAtFloatHex(float f)
        => Convert.ToHexString(BitConverter.GetBytes(f)).ToLowerInvariant();
}
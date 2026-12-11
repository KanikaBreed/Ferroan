// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// The terrain-edit lift for characters (Q147, P3.14a) — the character case
// P3.2e left here. `ReGroundAvatarsOnTerrainChange` (JoltScene.cs
// 3672-3689) runs at the tail of every `SetTerrain` swap (3605-3607) and
// lifts every avatar now below the new surface onto it: the seat is the new
// surface plus `StandHalf` (90) plus the avatar's feet offset (the harness's
// avatars carry zero, Harness.cs 614), and only a centre below the seat by
// more than `TerrainUnburyEps` (0.05 m, 3619) lifts — a lowered terrain
// never pulls an avatar down (3605-3607), and a flying avatar is lifted too
// (3669-3670). The write is the backend's `ReGroundCharacter`
// (JoltPhysicsBackend.cs 3819-3838): the position, the velocity zeroed, the
// moved velocity zeroed and `Placed` set, under the same gate the step runs
// under. The un-bury decision itself is `TryComputeUnbury` (3629-3633).
//
// The scene is the oracle's own: a standing avatar at (170, 60) on the flat
// 25 m course and a flying avatar 2 m above it at (180, 60). At heartbeat 5
// the real `JoltScene.SetTerrain` swaps the field up to 27 m — both avatars
// are buried and lifted to their 28.05 m seats inside the call — six
// heartbeats settle them on the new surface, and at heartbeat 12 another
// swap takes the field back down to 25 m: neither avatar is pulled, and the
// standing one falls the 2 m to its old seat and rests — the fall begins on
// the lowering's own heartbeat, so the swap step's fall is on the record.
// The recording carries the two avatars' backend state before and after each
// swap, the standing avatar's samples across both windows (the fall window
// starts at beat 12), and the swap geometry. Two reads must match.
//
// Recorder-only: it drives the pinned harness and the module, so it is
// removed from the no-native config project like the other recorder files.

using System.Globalization;
using System.Reflection;
using System.Text;
using Num = System.Numerics;
using OpenMetaverse;
using OpenSim.Region.PhysicsModules.Jolt;
using OpenSim.Region.PhysicsModules.Jolt.Backend;
using OpenSim.Region.PhysicsModules.Jolt.Harness;
using OpenSim.Region.PhysicsModules.SharedBase;

namespace Ferroan.JoltConfigOracle;

static partial class RecordOracle
{
    /// <summary>The heartbeat whose Input runs the raise.</summary>
    const int LiftSwapBeat = 5;

    /// <summary>The heartbeat whose Input runs the lowering.</summary>
    const int LiftLowerBeat = 12;

    /// <summary>The field heights: the flat course, the raise, the lowering
    /// back.</summary>
    const float LiftGround = 25f;
    const float LiftRaise = 27f;

    /// <summary>The flying avatar's height above the course at the spawn.</summary>
    const float FlyerAbove = 2f;

    /// <summary>2.5 s at 11 Hz: 28 heartbeats, the raise at 5 and the
    /// lowering at 12 leaving six settle samples and sixteen fall samples,
    /// the fall window starting on the lowering's own beat.</summary>
    const float LiftDuration = 2.5f;

    static string TerrainLiftText()
    {
        string first = CaptureTerrainLift();
        string second = CaptureTerrainLift();
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("terrain lift recording differed between two reads");
        return first;
    }

    static string CaptureTerrainLift()
    {
        var state = new TerrainLiftState();
        var scenario = new Scenario
        {
            Name = "terrain-lift",
            Description = "A standing avatar and a flying avatar on the flat course; the field swaps up to 27 m under them at heartbeat 5 and back down to 25 m at heartbeat 12.",
            DefaultDuration = _ => LiftDuration,
            Setup = run =>
            {
                // The standing avatar, as the harness adds one: the course
                // seat plus a centimetre of air (Harness.cs 607-608).
                run.AddAvatar(170f, 60f);
                state.Stand = run.Actor;
                // The flying avatar, 2 m above the course: the module's
                // AddAvatar the harness itself calls (614), feet offset zero.
                JoltScene scene = (JoltScene)run.PhysicsScene;
                state.Flyer = scene.AddAvatar(
                    Run.ActorLocalId + 1,
                    "Flyer",
                    new Vector3(180f, 60f, run.GroundAt(180f, 60f) + FlyerAbove),
                    run.AvatarBox,
                    0f,
                    true);
                state.StandId = CharacterHandle(state.Stand);
                state.FlyerId = CharacterHandle(state.Flyer);
            },
            Input = run =>
            {
                if (run.Heartbeats == LiftSwapBeat)
                {
                    JoltScene scene = (JoltScene)run.PhysicsScene;
                    state.StandBefore = ReadCharacter(run, state.StandId);
                    state.FlyerBefore = ReadCharacter(run, state.FlyerId);
                    // The raise: the real module path — SetTerrain swaps the
                    // field and runs ReGroundAvatarsOnTerrainChange inside
                    // the call, so the reads below already carry the lift.
                    scene.SetTerrain(FlatMap(LiftRaise));
                    state.StandRaised = ReadCharacter(run, state.StandId);
                    state.FlyerRaised = ReadCharacter(run, state.FlyerId);
                }
                if (run.Heartbeats == LiftLowerBeat)
                {
                    JoltScene scene = (JoltScene)run.PhysicsScene;
                    state.StandLowered = ReadCharacter(run, state.StandId);
                    state.FlyerLowered = ReadCharacter(run, state.FlyerId);
                    // The lowering, the same real path: the reads after the
                    // swap are the control that it pulled nobody — the pass
                    // only ever lifts up — and the fall window below starts
                    // on this beat's sample, so the swap step's own fall is
                    // recorded: the ground hold released at the swap's step,
                    // the avatar falling at once.
                    scene.SetTerrain(FlatMap(LiftGround));
                    state.StandAfterLower = ReadCharacter(run, state.StandId);
                    state.FlyerAfterLower = ReadCharacter(run, state.FlyerId);
                }
            },
        };
        var options = new HarnessOptions { RateHz = 11.0, PhysicsRateHz = 0.0 };
        RunResult result = Harness.Run(scenario, options);
        if (result.PhysicsRateHz != 0)
            throw new InvalidOperationException("terrain lift physics rate was " + result.PhysicsRateHz.ToString("R", CultureInfo.InvariantCulture));
        NativeIdentity native = RequireAnchor();
        ConfirmLoaded(native);
        return TerrainLiftText(result, state, native);
    }

    /// <summary>One avatar's backend state as a space-separated line: the
    /// controller's position, the reported and asked velocities, the support
    /// flag, the ground state and `Placed` — the fields the lift writes and
    /// the Rust replay reads back.</summary>
    static string ReadCharacter(Run run, uint handle)
    {
        JoltScene scene = (JoltScene)run.PhysicsScene;
        IPhysicsBackend backend = (IPhysicsBackend)Member(scene, "_backend");
        if (!backend.TryGetCharacterState(new CharacterId(handle), out CharacterState state))
            throw new InvalidOperationException("character state is missing");
        object table = Member(backend, "_characters");
        MethodInfo tryGet = table.GetType().GetMethod("TryGet", Inst)
            ?? throw new InvalidOperationException("character TryGet is missing");
        object[] args = { handle, null };
        if (!(bool)tryGet.Invoke(table, args) || args[1] == null)
            throw new InvalidOperationException("character record is missing");
        Num.Vector3 asked = (Num.Vector3)Member(args[1], "StepVelocity");
        bool placed = (bool)Member(args[1], "Placed");
        object controller = Member(args[1], "Character");
        object groundState = Member(controller, "GroundState");
        return string.Join(' ',
            F(state.Position.X), F(state.Position.Y), F(state.Position.Z),
            F(state.LinearVelocity.X), F(state.LinearVelocity.Y), F(state.LinearVelocity.Z),
            F(asked.X), F(asked.Y), F(asked.Z),
            LiftBit(state.IsSupported), groundState.ToString(), LiftBit(placed));
    }

    static string LiftBit(bool value) => value ? "1" : "0";

    static uint CharacterHandle(PhysicsActor actor)
    {
        object character = Member(actor, "_character");
        object value = Member(character, "Value");
        if (value is not uint handle)
            throw new InvalidOperationException("character handle is not a uint");
        return handle;
    }

    static string TerrainLiftText(RunResult result, TerrainLiftState state, NativeIdentity native)
    {
        var text = new StringBuilder();
        text.Append("format 1\n");
        text.Append("channel scene\n");
        text.Append("scenario terrain-lift\n");
        text.Append("baseline ").Append(Baseline).Append('\n');
        text.Append("heartbeat 1/11\n");
        text.Append("reads 2\n");
        text.Append("native_file ").Append(native.File).Append('\n');
        text.Append("native_size ").Append(native.Bytes.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("native_sha256 ").Append(native.Sha256).Append('\n');
        text.Append("native_rid ").Append(native.Rid).Append('\n');
        text.Append("native_origin ").Append(native.Origin).Append('\n');
        text.Append("package ").Append(JoltNative.PackageId).Append('\n');
        text.Append("package_version ").Append(JoltNative.PackageVersion).Append('\n');
        text.Append("swap_beat ").Append(LiftSwapBeat.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("lower_beat ").Append(LiftLowerBeat.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("frames ").Append(result.Samples.Count.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("stand_x ").Append(F(170f)).Append('\n');
        text.Append("stand_y ").Append(F(60f)).Append('\n');
        text.Append("flyer_x ").Append(F(180f)).Append('\n');
        text.Append("flyer_y ").Append(F(60f)).Append('\n');
        text.Append("raise_to ").Append(F(LiftRaise)).Append('\n');
        text.Append("lower_to ").Append(F(LiftGround)).Append('\n');
        // The two avatars around each swap: the settle reads (inside the
        // swap beat's Input, before `SetTerrain` runs) and the after reads
        // (after it returns — the lift is synchronous inside the call, and
        // the lowering's after reads are the control that it pulled nobody).
        text.Append("stand_before ").Append(state.StandBefore).Append('\n');
        text.Append("flyer_before ").Append(state.FlyerBefore).Append('\n');
        text.Append("stand_raised ").Append(state.StandRaised).Append('\n');
        text.Append("flyer_raised ").Append(state.FlyerRaised).Append('\n');
        text.Append("stand_lowered ").Append(state.StandLowered).Append('\n');
        text.Append("stand_after_lower ").Append(state.StandAfterLower).Append('\n');
        text.Append("flyer_lowered ").Append(state.FlyerLowered).Append('\n');
        text.Append("flyer_after_lower ").Append(state.FlyerAfterLower).Append('\n');
        // The standing avatar's samples across both windows: the settle on
        // the raised surface (beats 6-11) and the fall, landing and rest —
        // the fall window starts on the lowering's own beat (12), so the
        // swap step's fall is in the recording.
        for (int at = LiftSwapBeat + 1; at < LiftLowerBeat; at++)
            AppendLiftSample(text, "lift_sample", at, result.Samples[at]);
        for (int at = LiftLowerBeat; at < result.Samples.Count; at++)
            AppendLiftSample(text, "fall_sample", at, result.Samples[at]);
        return text.ToString().Replace("\r\n", "\n");
    }

    static void AppendLiftSample(StringBuilder text, string key, int at, Sample sample)
    {
        text.Append(key).Append(' ').Append(at.ToString(CultureInfo.InvariantCulture))
            .Append(' ').Append(F(sample.Position.X)).Append(' ').Append(F(sample.Position.Y)).Append(' ').Append(F(sample.Position.Z))
            .Append(' ').Append(F(sample.Velocity.X)).Append(' ').Append(F(sample.Velocity.Y)).Append(' ').Append(F(sample.Velocity.Z))
            .Append(" touching ").Append(sample.Touching ? "1" : "0")
            .Append(" active ").Append(sample.Active.ToString(CultureInfo.InvariantCulture))
            .Append('\n');
    }

    private sealed class TerrainLiftState
    {
        internal PhysicsActor Stand;
        internal PhysicsActor Flyer;
        internal uint StandId;
        internal uint FlyerId;
        internal string StandBefore = "";
        internal string FlyerBefore = "";
        internal string StandRaised = "";
        internal string FlyerRaised = "";
        internal string StandLowered = "";
        internal string FlyerLowered = "";
        internal string StandAfterLower = "";
        internal string FlyerAfterLower = "";
    }
}
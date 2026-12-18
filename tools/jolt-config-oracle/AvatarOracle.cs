// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// Q394 (P3.3h): the avatar-stand, avatar-walk and avatar-stand-up-inside
// recordings. The first two run the harness scenarios of the same name
// (Harness.cs: avatar-stand stands 10 s on the slope course's first slope;
// avatar-walk walks the scene's walk speed 4.096 m/s east for 5 s on level
// ground); avatar-stand-up-inside runs the harness scenario of that name in
// AvatarHitScenarios.cs — an avatar added at 1 s at the middle of a fixed
// 2 m cube, as ScenePresence.StandUp places one with no clearance check,
// the placed set-out case. All three run at physics rate 0, one step per
// 1/11 s heartbeat, on the deterministic linux-x64 joltc the pin records
// (origin Rebuilt, joltc 886e0886, Jolt e77f1755).
//
// A scenario whose avatar arrives mid-run (avatar-stand-up-inside) captures
// from the heartbeat that adds it: the recording's `arrival` field counts
// the heartbeats before the avatar, its state and sample lines are the
// avatar's alone, and `frames` counts those pairs. The pre-arrival samples
// are the cube part's and are not written.
//
// Each recording stores:
//   - the provenance of the run (anchor, revision, baseline, options);
//   - the terrain: the course formula, its 256 row heights and a digest of
//     the 256 x 256 map, so a Rust replay can prove its own heightfield and
//     spawn seat before it blames the character bits;
//   - the character as CreateCharacter received it (the descriptor fields,
//     the capsule, the mass, the user data) and as the backend recorded it
//     (the record's tuning fields, the query marker's body id, handle, layer
//     and user data, the character handle), plus the native settings and the
//     extended-update constants a port has to rebuild bit for bit;
//   - one state line per heartbeat: the post-step CharacterVirtual position
//     and reported (MovedVelocity) and asked (StepVelocity) velocities, the
//     ground state, support, slide, ground body handle, ground-is-terrain
//     flag, ground normal, the query marker's position after its sync, the
//     engine's awake-body count and the Placed flag. State 0 is the state at
//     creation, before the first heartbeat; state k is the state after
//     heartbeat k-1;
//   - one sample line per heartbeat, the harness's own read after the drain
//     (position, velocity, touching, awake count), which closes the series
//     the state lines leave at heartbeat N-2.
//
// The contact reporting, the sensor sweep and the strike paths inside
// StepCharacter are not part of these recordings: the scenarios have no
// dynamic body, no sensor and no fast body, so those branches cannot move a
// bit here. They belong to the contact, sensor and push rows — but the
// pushes' own arithmetic has its recording: avatar-pushes.txt, the fourth
// channel, drives the pinned backend directly (no scenario, no stepping)
// and records what `ApplyPushes` (4031-4062) returns and writes for vectors
// chosen so the quadratic's root, the cap, the flying branch, the slow-only
// clamp and the allowance refill are each observable, under three caps (5, 0
// and NaN — the last two taking the early return `!(cap > 0f)`, 4034). The
// Rust unit test compares every recorded bit.
// Two reads must match. The pinned checkout is not modified.
//
// Q145 (P3.13b) adds five more channels, all harness scenarios and all with
// the same two-read rule: `avatar-run` (the run's intent and its distinct
// reported speed), `avatar-buoyancy-1` and `avatar-buoyancy-half` (the ledge,
// at the gravity scale's two non-zero points) and `avatar-fly-buoyancy` with
// `avatar-fly-buoyancy-0` (one flight with an attachment's buoyancy on the
// actor and one with none, which the flying branch must ignore either way).
// Each harness-channel recording also carries the pin's own steady-speed
// measurement (`steady`, `steady_horizontal`, from Harness.Summarise
// 2149-2154) and the record's buoyancy (`desc_buoyancy`).
//
// Q574 (P3.87) adds the speed modifier the harness option carries and the
// refusal of a non-finite target. `ScenePresence.AddNewMovement` scales the
// normalised direction by `SpeedModifier * thisAddSpeedModifier`
// (`ScenePresence.cs` 4022 at Pin10 `7dbaf74dd6`) and the actor receives the
// product as its `TargetVelocity`; the harness plays that role with
// `AvatarWalk * r.Options.AvatarSpeedModifier` (`Harness.cs` 783, 1180-1181
// and 1203), and `HarnessOptions.AvatarSpeedModifier`'s own comment names
// `ScenePresence.SpeedModifier (osSetSpeed)` (`Harness.cs` 87-88). The pin
// measures the same knob at 2 and 0.5 on five channels, these two included
// (`AvatarSpeedTests.Cores_speed_modifier_still_scales_the_speed` 96-108,
// inside the 2 percent band `Within` 36-40 sets); this row records it at 1, 2,
// 4, 0 and -1. The modifier-1 point is the two committed channels above, which
// the harness runs at its own default of 1f and so carry no `speed_modifier`
// line; every recording this row adds writes the value it ran under.
// `avatar-guard.txt` is no scenario: the pinned backend driven directly records
// what `SetCharacterMovement` (3954-3966) stores for a finite desired velocity
// and leaves alone for the four non-finite ones.
//
// Q147 (P3.14a) adds the jump channel, `avatar-jump`, with the same
// two-read rule. It is the one scenario that sets a release, so its recording
// also carries the pin's release measurement (`release_t`, `peak_rise`, from
// Harness.Summarise 2122-2133) that `AvatarJumpTests.cs` 20-48 bounds.
//
// Q146 (P3.13c) adds the flight row's four channels. `avatar-fly-up` and
// `avatar-fly-down` are the harness's own vertical scenarios (Harness.cs
// 1220-1243), measured by Harness.VerticalSpeed (883-893): the vertical speed
// from t = 1 s to the end is `steady`, the horizontal drift over the same
// time `steady_horizontal`, the leak AvatarSpeedTests.cs 56-68 requires
// inside [0, 0.05] m/s while `steady` sits within 2 percent of 16.00 up and
// 22.87 down. `avatar-fly-to-walk` is the harness's `avatar-fly` with
// ScenePresence's fly-off written into its Input: at the first heartbeat
// whose time is at or past 1 s the Flying flag goes false and the request
// becomes the walk request, the flag first as the agent update writes it
// (ScenePresence.cs 2917-2921), and the recording carries the flip beat as
// `walk_at` so a replay flips its own intent at the same heartbeat.
// `avatar-mass` is no scenario — the pinned backend driven directly, like
// avatar-pushes: the record created, then one step walking, flying and
// walking again, with the controller's mass (CharacterVirtual.Mass, the
// property 4261-4262 writes) and the record's own Mass read back after each.
// It closes that StepCharacter switches the controller mass to
// FlyingCharacterMass (0.001, 4379) while the record flies and back to the
// record's Mass otherwise (4256-4262) — the mass the controller carries
// against supports — and that the record's Mass, the real avatar mass a
// strike meets objects with (the comment at 4257-4259; Strike spends it at
// 3426, on the path StrikeAvatarsInTheWay 3630-3645 a later row's), no step
// touches.

using System.Globalization;
using System.Reflection;
using System.Security.Cryptography;
using System.Text;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Region.PhysicsModules.Jolt;
using OpenSim.Region.PhysicsModules.Jolt.Backend;
using OpenSim.Region.PhysicsModules.Jolt.Harness;
using OpenSim.Region.PhysicsModules.SharedBase;
using Num = System.Numerics;

namespace Ferroan.JoltConfigOracle;

static partial class RecordOracle
{
    static string AvatarStandText()
    {
        string first = CaptureAvatar("avatar-stand");
        string second = CaptureAvatar("avatar-stand");
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("avatar-stand recording differed between two reads");
        return first;
    }

    static string AvatarWalkText()
    {
        string first = CaptureAvatar("avatar-walk");
        string second = CaptureAvatar("avatar-walk");
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("avatar-walk recording differed between two reads");
        return first;
    }

    static string AvatarStandUpInsideText()
    {
        string first = CaptureAvatar("avatar-stand-up-inside");
        string second = CaptureAvatar("avatar-stand-up-inside");
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("avatar-stand-up-inside recording differed between two reads");
        return first;
    }

    static string AvatarPushesText()
    {
        string first = CaptureAvatarPushes();
        string second = CaptureAvatarPushes();
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("avatar-pushes recording differed between two reads");
        return first;
    }

    // Q145 (P3.13b), the four recordings the walk-and-run row closes on.
    //
    // avatar-run is the harness's own run scenario (Harness.cs 1196-1206): the
    // avatar walks east on level ground with always-run on and the walk request
    // (4.096 m/s), as ScenePresence sends both. Its intent is therefore the run
    // factor's speed against the walk recording's, and the two report distinct
    // steady speeds (AvatarSpeedTests.cs 25-53's 3.20 and 5.13, inside the 2
    // percent band).
    //
    // avatar-buoyancy-1 and avatar-buoyancy-half are the harness's ledge
    // scenarios (AvatarForceScenarios.cs 47-71): an avatar on the 4 x 4 m
    // platform whose top is 3 m above level ground at (170, 60), walking east
    // off it from 0.5 s, with an attachment's buoyancy on its actor. They are
    // the gravity scale's two non-zero points — `gz = Gravity.Z * (1 -
    // rec.Buoyancy)` (4118) is 0 at buoyancy 1, so the avatar holds its height
    // across the air, and -Gravity.Z / 2 at buoyancy 0.5, so it falls at half
    // gravity (AvatarBuoyancyHoverVelocityTests.cs 121-139 measures both).
    //
    // avatar-fly-buoyancy and avatar-fly-buoyancy-0 are the harness's
    // avatar-fly scenario, the first with an attachment's buoyancy set on the
    // actor and the second with none. The flying branch (4148-4164) reads no
    // gz, the late gravity (4266-4273) needs a falling flag that branch never
    // sets, and stick (4249) short-circuits on Flying, so the two runs must
    // agree in every line but the recorded buoyancy. Recording both is what
    // measures that: one run at buoyancy 1 cannot tell "reads no gz" from
    // "reads a gz that happens to be zero", and the Rust replay closes each of
    // the two against the port, so the scale's inertness in flight is evidence
    // from the pin and not a reading of its source.
    static string AvatarRunText()
    {
        string first = CaptureAvatar("avatar-run");
        string second = CaptureAvatar("avatar-run");
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("avatar-run recording differed between two reads");
        return first;
    }

    static string AvatarBuoyancyText(string scenarioName)
    {
        string first = CaptureAvatar(scenarioName);
        string second = CaptureAvatar(scenarioName);
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException(scenarioName + " recording differed between two reads");
        return first;
    }

    static string AvatarFlyBuoyancyText()
    {
        string first = CaptureAvatar("avatar-fly", 1f);
        string second = CaptureAvatar("avatar-fly", 1f);
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("avatar-fly-buoyancy recording differed between two reads");
        return first;
    }

    // The same scenario with no buoyancy ever set on the actor, which leaves the
    // record's own field at zero (5567) and asks the full gz. The two recordings
    // must differ in that one field and nowhere else.
    static string AvatarFlyNoBuoyancyText()
    {
        string first = CaptureAvatar("avatar-fly");
        string second = CaptureAvatar("avatar-fly");
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("avatar-fly-buoyancy-0 recording differed between two reads");
        return first;
    }

    /// <summary>Q574's channel recordings: the fixture name, the harness
    /// scenario it runs and the speed modifier under it. The manifest and the
    /// write blocks both read this list, so the two cannot drift apart, and the
    /// Rust replay reads the modifier out of each fixture's own header.
    ///
    /// The run scenario's modifier-4 point is not in the list and its fixture
    /// is not committed, and that is a measured departure rather than an
    /// oversight: 20.520000457763672 m/s east from x 170 for the scenario's 5 s
    /// asks for 102.60000228881836 m of travel on a `Course.Size` 256 m course,
    /// so the pin's own region clamp (`JoltCharacter.KeepInRegion` 221-234,
    /// called from the drain at 187, `_module.RegionSizeX - EdgeMargin`) holds
    /// the avatar at x 255.99000549316406 from sample 46 through 54 and the
    /// harness's path measure averages the clamped span to
    /// 16.36751937866211 m/s, which is that recording's own `steady_horizontal`
    /// and 3.74 m/s below the 2 percent band's floor. Ferroan ports no actor
    /// object, so that drain has no caller here — `keep_in_region` is the pure
    /// law in `character.rs` and the file oracle is its only exercise — and the
    /// Rust replay parts from the recording on that same sample 46, at x
    /// 257.6760559082031 against the pin's 255.99000549316406, 1.686 m past the
    /// edge. docs/found/Q574.md records the measurement, D188 records the
    /// departure in the registry, and P3.14c (Q149) is the row that owns the
    /// clamp. Every other point of both scenarios stays
    /// on the course.</summary>
    internal static readonly (string File, string Scenario, float Modifier)[] SpeedModifierChannels =
    {
        ("avatar-walk-mod-2", "avatar-walk", 2f),
        ("avatar-walk-mod-4", "avatar-walk", 4f),
        ("avatar-walk-mod-0", "avatar-walk", 0f),
        ("avatar-walk-mod-neg", "avatar-walk", -1f),
        ("avatar-run-mod-2", "avatar-run", 2f),
        ("avatar-run-mod-0", "avatar-run", 0f),
        ("avatar-run-mod-neg", "avatar-run", -1f),
    };

    // Q574 (P3.87): the walk and run channels at the four non-default speed
    // modifiers the row names, each taken twice like every other channel here.
    // The harness scenario multiplies its request by
    // `r.Options.AvatarSpeedModifier` (`Harness.cs` 1180-1181 and 1203), the
    // product `ScenePresence.AddNewMovement` hands the actor as its
    // `TargetVelocity` (`ScenePresence.cs` 4022 and 4058 at Pin10), and the
    // actor's `DesiredVelocity()` then scales it by the `[Jolt]` walk or run
    // factor (`JoltCharacter.cs` 254-265). The modifier-1 point is the two
    // committed channels, which the harness runs at its own 1f default.
    static string AvatarModifierText(string scenarioName, float modifier)
    {
        string first = CaptureAvatar(scenarioName, null, modifier);
        string second = CaptureAvatar(scenarioName, null, modifier);
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException(
                scenarioName + " at speed modifier " + modifier.ToString(CultureInfo.InvariantCulture)
                + " recording differed between two reads");
        return first;
    }

    static string AvatarGuardText()
    {
        string first = CaptureAvatarGuard();
        string second = CaptureAvatarGuard();
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("avatar-guard recording differed between two reads");
        return first;
    }

    // `SetCharacterMovement` (3954-3966) refuses a non-finite desired velocity
    // before it takes the character gate, so the last finite one stands. The
    // probe drives the pinned backend directly, as `avatar-pushes.txt` does —
    // no scenario, no stepping — and reads the record's three intent fields and
    // the character state back after every write. Each refusal asks for the
    // jump and flying flags flipped, which is what tells "the guard returned
    // first" from "the guard ran after the store": a store that had happened
    // before the check would answer the flipped flags. The fourth write puts
    // the non-finite lane in Y, so a length test and a per-component test are
    // told apart (`IsFinite` 2033 checks the three components).
    //
    // The pin asserts the same two things itself: `NonFiniteGuardTests`'
    // `Mutator_drops_and_counts_non_finite` for `SetCharacterMovement`, and
    // `Actor_setters_call_the_guard_first` for `JoltCharacter.cs`'s
    // `TargetVelocity` (352-362). This port keeps no actor object: the actor's
    // guard law is `character.rs`'s `store_target` (P3.13a1) and the refusal
    // below it is `set_character_movement`, which answers a bound error and
    // leaves the stored intent. The pin counts a refusal in
    // `GetCapacityStats().RejectedNonFinite`; this port's counter does not move,
    // the gap docs/found/Q145.md records for the buoyancy setter.
    static string CaptureAvatarGuard()
    {
        NativeIdentity native = RequireAnchor();
        var text = new StringBuilder();
        text.Append(FormatLine).Append('\n');
        text.Append("channel backend\n");
        text.Append("scenario avatar-guard\n");
        text.Append("baseline ").Append(Baseline).Append('\n');
        text.Append("source JoltPhysicsBackend.cs 3954-3966\n");
        text.Append("source_record JoltPhysicsBackend.cs 5550-5554\n");
        text.Append("source_guard JoltPhysicsBackend.cs 2033-2041\n");
        text.Append("native_file ").Append(native.File).Append('\n');
        text.Append("native_size ").Append(native.Bytes.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("native_sha256 ").Append(native.Sha256).Append('\n');
        text.Append("native_rid ").Append(native.Rid).Append('\n');
        text.Append("native_origin ").Append(native.Origin).Append('\n');
        // The descriptor the character is created from, the same block the push
        // probe writes: `SetCharacterMovement` reads none of it, but the record
        // has to exist for the calls to have anything to write to.
        CharacterDesc desc = CharacterDesc.Default;
        desc.Position = new Num.Vector3(128f, 128f, 30f);
        desc.UserData = 4242u;
        AppendPushDesc(text, desc);
        var backend = new JoltPhysicsBackend();
        try
        {
            backend.Initialize(PhysicsBackendSettings.Default);
            CharacterId id = backend.CreateCharacter(desc);
            if (!id.IsValid)
                throw new InvalidOperationException("avatar-guard character was refused");
            object table = Member(backend, "_characters");
            MethodInfo tryGet = table.GetType().GetMethod("TryGet", Inst)
                ?? throw new InvalidOperationException("character TryGet is missing");
            object[] args = { id.Value, null };
            if (tryGet.Invoke(table, args) is not bool found || !found || args[1] == null)
                throw new InvalidOperationException("avatar-guard character record is missing");
            object rec = args[1];
            // A walk's worth of intent in the record's own units: the walk
            // factor's speed, so the finite value is a speed a real avatar
            // asks for and not an arbitrary one.
            Num.Vector3 finite = new Num.Vector3(3.20f, 0f, 0f);
            AppendGuardWrite(text, "finite", finite, false, false, rec, backend, id);
            AppendGuardWrite(text, "nan", new Num.Vector3(float.NaN, 0f, 0f), true, true, rec, backend, id);
            AppendGuardWrite(
                text, "nan-y", new Num.Vector3(finite.X, float.NaN, 0f), true, true, rec, backend, id);
            AppendGuardWrite(
                text, "positive-infinity", new Num.Vector3(float.PositiveInfinity, 0f, 0f), true, true, rec, backend, id);
            AppendGuardWrite(
                text, "negative-infinity", new Num.Vector3(float.NegativeInfinity, 0f, 0f), true, true, rec, backend, id);
        }
        finally
        {
            backend.Dispose();
        }
        ConfirmLoaded(native);
        return text.ToString().Replace("\r\n", "\n");
    }

    static void AppendGuardWrite(
        StringBuilder text,
        string name,
        Num.Vector3 desired,
        bool jump,
        bool flying,
        object rec,
        JoltPhysicsBackend backend,
        CharacterId id)
    {
        backend.SetCharacterMovement(id, desired, jump, flying);
        Num.Vector3 stored = (Num.Vector3)Member(rec, "DesiredVelocity");
        bool storedJump = (bool)Member(rec, "JumpRequested");
        bool storedFlying = (bool)Member(rec, "Flying");
        if (!backend.TryGetCharacterState(id, out CharacterState state))
            throw new InvalidOperationException("avatar-guard character state is missing");
        text.Append("write ").Append(name).Append('\n');
        text.Append("  asked ").Append(F(desired.X)).Append(' ').Append(F(desired.Y))
            .Append(' ').Append(F(desired.Z)).Append('\n');
        text.Append("  asked_jump ").Append(AvatarCapture.Bit(jump)).Append('\n');
        text.Append("  asked_flying ").Append(AvatarCapture.Bit(flying)).Append('\n');
        text.Append("  stored ").Append(F(stored.X)).Append(' ').Append(F(stored.Y))
            .Append(' ').Append(F(stored.Z)).Append('\n');
        text.Append("  stored_jump ").Append(AvatarCapture.Bit(storedJump)).Append('\n');
        text.Append("  stored_flying ").Append(AvatarCapture.Bit(storedFlying)).Append('\n');
        text.Append("  state_position ").Append(F(state.Position.X)).Append(' ').Append(F(state.Position.Y))
            .Append(' ').Append(F(state.Position.Z)).Append('\n');
        text.Append("  state_velocity ").Append(F(state.LinearVelocity.X)).Append(' ').Append(F(state.LinearVelocity.Y))
            .Append(' ').Append(F(state.LinearVelocity.Z)).Append('\n');
        text.Append("  state_supported ").Append(AvatarCapture.Bit(state.IsSupported)).Append('\n');
    }

    // Q147 (P3.14a) adds the jump channel: the harness's `avatar-jump`
    // (Harness.cs 1245-1261) — an avatar standing on level ground at (170, 60)
    // that jumps once at t = 1 s (`r.ReleaseAt = 1.0`, and `Actor.AvatarJump(0f)`
    // on the first heartbeat whose `r.Now` is at or after it, k = 11 at 11 Hz).
    // It is the only avatar scenario that sets a release, so its recording also
    // carries the pin's own release measurement (`release_t` and `peak_rise`,
    // from Harness.Summarise 2122-2133: the rise above the release sample's Z
    // that the samples after the release reach). `AvatarJumpTests.cs` 34-48
    // bounds that rise against the launch-speed parabola's peak
    // (`LaunchSpeed^2 / (2 * Gravity)`), and bounds every post-launch sample
    // against the same parabola within 2 mm; Q147 measures the replay's own
    // samples the same way and compares both against this recording.
    static string AvatarJumpText()
    {
        string first = CaptureAvatar("avatar-jump");
        string second = CaptureAvatar("avatar-jump");
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("avatar-jump recording differed between two reads");
        return first;
    }

    // Q147 (P3.14a): the unsupported jump attempt, end to end through the
    // real module. The harness has no airborne-jump scenario, so this one is
    // the oracle's own: an avatar, not flying, arrives 3 m above the seat at
    // (170, 60) and falls; `AvatarJump(0f)` fires once in the air, on the
    // first heartbeat at or after 0.5 s (k = 6 at 11 Hz — `r.Now = k * r.Dt`
    // before each Input, Harness.cs 1908-1916). The step finds no walkable
    // ground (4186), the drain releases the latch on the unsupported state
    // (JoltCharacter.cs 205-210), and the landing does not re-jump. Each
    // state line carries the module's latch bit, so the press latching and
    // the air drain releasing it are in the recording itself.
    static string AvatarJumpAirText()
    {
        string first = CaptureAvatarScenario(NewJumpAirScenario(), true);
        string second = CaptureAvatarScenario(NewJumpAirScenario(), true);
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("avatar-jump-air recording differed between two reads");
        return first;
    }

    /// <summary>The oracle's own airborne-jump scenario, with a fresh press
    /// flag per run: the two reads must match, and a flag shared across them
    /// would let the second run skip its press.</summary>
    static Scenario NewJumpAirScenario()
    {
        bool[] jumped = { false };
        return new Scenario
        {
            Name = "avatar-jump-air",
            Description = "An avatar, not flying, arrives 3 m above level ground, jumps once in the air at t = 0.5 s and lands without re-jumping.",
            DefaultDuration = _ => 4f,
            Setup = run =>
            {
                run.AddAvatarAt(
                    new Vector3(170f, 60f, run.GroundAt(170f, 60f) + 3f + run.AvatarStandHalf),
                    false);
            },
            Input = run =>
            {
                if (!jumped[0] && run.Now >= 0.5)
                {
                    run.Actor.AvatarJump(0f);
                    jumped[0] = true;
                }
            },
        };
    }

    // The same capture over an oracle-defined scenario rather than a harness
    // one: the airborne jump (Q147) has no harness scenario, and the
    // unsupported attempt closes on the real module's own run. The latch bit
    // is this variant's alone, so no other fixture moves.
    static string CaptureAvatarScenario(Scenario source, bool latchBits)
    {
        NativeIdentity native = RequireAnchor();
        var capture = new AvatarCapture { LatchBits = latchBits };
        var scenario = new Scenario
        {
            Name = source.Name,
            Description = source.Description,
            Slopes = source.Slopes,
            UsesSlope = source.UsesSlope,
            DefaultDuration = source.DefaultDuration,
            DefaultHold = source.DefaultHold,
            World = source.World,
            Setup = run =>
            {
                source.Setup(run);
                capture.Attach(source.Name, run);
            },
            Input = run =>
            {
                source.Input(run);
                capture.BeforeHeartbeat();
            },
            Steady = source.Steady,
            SteadyFromPath = source.SteadyFromPath,
            Gap = source.Gap,
            PassedThrough = source.PassedThrough,
            UsesShot = source.UsesShot,
            AllowsTerrainFile = source.AllowsTerrainFile,
        };
        RunResult result = Harness.Run(scenario, new HarnessOptions { PhysicsRateHz = 0 });
        ConfirmLoaded(native);
        capture.Finish(source.Name, result);
        return capture.Text(source.Name, result, native);
    }

    // Q146 (P3.13c), the two vertical flights. The harness's own scenarios
    // (Harness.cs 1220-1243): straight up from 30 m above the course and
    // straight down from 300 m, the fly request each way, because the viewer
    // sends the same fast flag going down as going up. Their SteadyFromPath
    // is Harness.VerticalSpeed (883-893): the absolute vertical displacement
    // from the first sample at or after t = 1 s to the last, over the time
    // between them, is `steady`; the horizontal drift over the same span is
    // `steady_horizontal`. AvatarSpeedTests.cs 56-68 holds `steady` within 2
    // percent of 16.00 up and 22.87 down, and `steady_horizontal` inside
    // [0, 0.05] m/s — the row's vertical-flight leak bound — at one physics
    // step per heartbeat, the rate these two record at.
    static string AvatarFlyUpText()
    {
        string first = CaptureAvatar("avatar-fly-up");
        string second = CaptureAvatar("avatar-fly-up");
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("avatar-fly-up recording differed between two reads");
        return first;
    }

    static string AvatarFlyDownText()
    {
        string first = CaptureAvatar("avatar-fly-down");
        string second = CaptureAvatar("avatar-fly-down");
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("avatar-fly-down recording differed between two reads");
        return first;
    }

    // Q146, the flight returning to walk. The harness has no fly-off scenario,
    // so this wraps `avatar-fly` and writes ScenePresence's fly-off into its
    // Input: at the first heartbeat whose time is at or past FlyToWalkAt the
    // Flying flag goes false — the flag first, as the agent update writes it
    // before the movement applies (ScenePresence.cs 2917-2921, then
    // AddNewMovement) — and the request becomes the walk request at the
    // scene's speed modifier. Both setters push the movement
    // (JoltCharacter.cs Flying 364-368 and TargetVelocity 353-362, through
    // PushMovement 239-249), and both land before the step, so the step reads
    // the final state: the walk factor's intent and the walk branch — gravity
    // resumes, and the controller mass returns to the record's on that step
    // (4256-4262). The flip beat is the count of heartbeats completed when
    // the Input ran; the recording carries it as `walk_at`, and the Rust
    // replay reads that field and flips at the same heartbeat, the way it
    // reads `arrival`.
    const float FlyToWalkAt = 1.0f;

    static string AvatarFlyToWalkText()
    {
        string first = CaptureAvatarFlyToWalk();
        string second = CaptureAvatarFlyToWalk();
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("avatar-fly-to-walk recording differed between two reads");
        return first;
    }

    static string CaptureAvatarFlyToWalk()
    {
        NativeIdentity native = RequireAnchor();
        var capture = new AvatarCapture();
        Scenario source = Harness.Find("avatar-fly");
        bool flipped = false;
        var scenario = new Scenario
        {
            Name = source.Name,
            Description = source.Description
                + " The fly goes off at 1 s: the Flying flag false and the walk request, as ScenePresence writes them.",
            Slopes = source.Slopes,
            UsesSlope = source.UsesSlope,
            DefaultDuration = source.DefaultDuration,
            DefaultHold = source.DefaultHold,
            World = source.World,
            Setup = run =>
            {
                source.Setup(run);
                capture.Attach(source.Name, run);
            },
            Input = run =>
            {
                source.Input(run);
                if (!flipped && run.Now >= FlyToWalkAt - 1e-9)
                {
                    flipped = true;
                    run.Actor.Flying = false;
                    run.Actor.TargetVelocity = new Vector3(
                        AvatarForceScenarios.WalkRequest * run.Options.AvatarSpeedModifier, 0f, 0f);
                    capture.WalkAt = run.Heartbeats;
                }
                capture.BeforeHeartbeat();
            },
            Steady = source.Steady,
            SteadyFromPath = source.SteadyFromPath,
            Gap = source.Gap,
            PassedThrough = source.PassedThrough,
            UsesShot = source.UsesShot,
            AllowsTerrainFile = source.AllowsTerrainFile,
        };
        RunResult result = Harness.Run(scenario, new HarnessOptions { PhysicsRateHz = 0 });
        ConfirmLoaded(native);
        if (!flipped)
            throw new InvalidOperationException("avatar-fly-to-walk never flipped to walk");
        capture.Finish(source.Name, result);
        return capture.Text(source.Name, result, native);
    }

    // Q146, the contact mass. Like avatar-pushes this drives the pinned
    // backend directly — no scenario, no terrain, no stepping but the three
    // below — and reads what the pin's own StepCharacter writes: the
    // controller's mass (CharacterVirtual.Mass, the property 4261-4262 sets)
    // and the record's Mass (the field 4260 reads for the walk branch and
    // the comment at 4257-4259 names as the strike's: "Its mass for meeting
    // objects stays rec.Mass (Strike)"). The cases: the character as created,
    // then one step walking, flying and walking again, the movement set
    // through the pin's own SetCharacterMovement (3954-3966) before each
    // step. FlyingCharacterMass (4379) is reflected, not assumed, and the
    // strike path it is kept separate from (StrikeAvatarsInTheWay 3630-3645,
    // whose Strike spends the record's Mass at 3426) is a later row's; what
    // this closes is the data the two
    // paths read — the controller mass switching with the Flying flag and
    // the record's Mass, the real avatar mass, untouched by every step.
    const float MassProbeDt = 0.5f;

    static string AvatarMassText()
    {
        string first = CaptureAvatarMass();
        string second = CaptureAvatarMass();
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("avatar-mass recording differed between two reads");
        return first;
    }

    static string CaptureAvatarMass()
    {
        NativeIdentity native = RequireAnchor();
        var text = new StringBuilder();
        text.Append("format 1\n");
        text.Append("channel backend\n");
        text.Append("scenario avatar-mass\n");
        text.Append("baseline ").Append(Baseline).Append('\n');
        text.Append("source JoltPhysicsBackend.cs 4256-4262\n");
        text.Append("source_flying_mass JoltPhysicsBackend.cs 4379\n");
        text.Append("source_strike JoltPhysicsBackend.cs 3630-3645\n");
        text.Append("native_file ").Append(native.File).Append('\n');
        text.Append("native_size ").Append(native.Bytes.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("native_sha256 ").Append(native.Sha256).Append('\n');
        text.Append("native_rid ").Append(native.Rid).Append('\n');
        text.Append("native_origin ").Append(native.Origin).Append('\n');
        text.Append("dt ").Append(F(MassProbeDt)).Append('\n');
        var settings = PhysicsBackendSettings.Default;
        var backend = new JoltPhysicsBackend();
        try
        {
            backend.Initialize(settings);
            CharacterDesc desc = CharacterDesc.Default;
            desc.Position = new Num.Vector3(128f, 128f, 30f);
            desc.UserData = 4243u;
            AppendPushDesc(text, desc);
            CharacterId id = backend.CreateCharacter(desc);
            if (!id.IsValid)
                throw new InvalidOperationException("mass probe character was refused");
            object table = Member(backend, "_characters");
            MethodInfo tryGet = table.GetType().GetMethod("TryGet", Inst)
                ?? throw new InvalidOperationException("character TryGet is missing");
            object[] args = { id.Value, null };
            if (tryGet.Invoke(table, args) is not bool found || !found || args[1] == null)
                throw new InvalidOperationException("mass probe character record is missing");
            object rec = args[1];
            object controller = Member(rec, "Character")
                ?? throw new InvalidOperationException("mass probe controller is missing");
            MethodInfo step = typeof(JoltPhysicsBackend)
                    .GetMethod("StepCharacter", BindingFlags.Instance | BindingFlags.NonPublic)
                ?? throw new InvalidOperationException("StepCharacter is missing");
            const BindingFlags pinned = BindingFlags.Static | BindingFlags.Public | BindingFlags.NonPublic;
            float flyingMass = (float)typeof(JoltPhysicsBackend)
                .GetField("FlyingCharacterMass", pinned)!.GetValue(null)!;
            if (!float.Equals(flyingMass, 0.001f))
                throw new InvalidOperationException("the pin's flying mass is " + F(flyingMass) + ", not 0.001");
            text.Append("flying_mass ").Append(F(flyingMass)).Append('\n');
            Num.Vector3 rest = Num.Vector3.Zero;
            AppendMassCase(text, "created", rec, controller, null, backend, id, rest, false);
            AppendMassCase(text, "walk", rec, controller, step, backend, id, rest, false);
            AppendMassCase(text, "fly", rec, controller, step, backend, id, rest, true);
            AppendMassCase(text, "walk-again", rec, controller, step, backend, id, rest, false);
        }
        finally
        {
            backend.Dispose();
        }
        ConfirmLoaded(native);
        return text.ToString().Replace("\r\n", "\n");
    }

    static void AppendMassCase(
        StringBuilder text,
        string name,
        object rec,
        object controller,
        MethodInfo step,
        JoltPhysicsBackend backend,
        CharacterId id,
        Num.Vector3 desired,
        bool flying)
    {
        float before = (float)Member(controller, "Mass");
        if (step != null)
        {
            backend.SetCharacterMovement(id, desired, false, flying);
            step.Invoke(backend, new object[] { rec, MassProbeDt });
        }
        float after = (float)Member(controller, "Mass");
        float recMass = (float)Member(rec, "Mass");
        bool recFlying = (bool)Member(rec, "Flying");
        text.Append("case ").Append(name).Append('\n');
        text.Append("  stepped ").Append(step != null ? "1" : "0").Append('\n');
        text.Append("  flying ").Append(AvatarCapture.Bit(flying)).Append('\n');
        text.Append("  mass_before ").Append(F(before)).Append('\n');
        text.Append("  mass_after ").Append(F(after)).Append('\n');
        text.Append("  rec_mass ").Append(F(recMass)).Append('\n');
        text.Append("  rec_flying ").Append(AvatarCapture.Bit(recFlying)).Append('\n');
    }

    // Q109b (P3.13a2), the marker after the bind. Like avatar-mass and
    // avatar-pushes this drives the pinned backend directly — no scenario, no
    // terrain, no stepping — and records what `CreateCharacter` leaves of its
    // query marker (3084-3123) in the two table states the row names:
    //
    //   - the open table: the bind leaves the marker — a kinematic body on the
    //     AvatarQuery layer (3091-3097) whose record carries the descriptor's
    //     user data (3108-3123), whose own body state reads the same user data
    //     and position back (`TryGetBodyState`, 2996-3018), and whose
    //     visibility the two casts pin: found by exactly the filters that name
    //     Avatar (`QueryFilterAllows`, 4931-4934 — "filter=Static/Dynamic/
    //     Terrain do NOT return it"), by no other;
    //   - the full table (`MaxBodies` reached): the bind still creates the
    //     character and refuses only the marker — counted in
    //     `BodyCreateFailures`, whose documentation names "avatar query
    //     markers" (IPhysicsBackend.cs 534-539), nothing recorded against the
    //     invalid id, `MarkerBodyId` left 0 and no marker record (3099-3105),
    //     and the Avatar-filter cast finds no avatar.
    //
    // The fill is the terrain-refusal case's: static boxes through
    // `CreateBody` (RecordOracle.cs `AppendTerrainCase`), because the scene's
    // own box admission reserves the terrain slot and can never fill the table.
    // The cast both cases run is straight down from two metres above the
    // descriptor: the marker's top is the capsule's apex — the default
    // half-height 0.45 plus radius 0.30 over the centre — and the ten-metre
    // max reaches it with room. The descriptor's user data continues the
    // backend-probe series (the pushes run 4242, the mass probe 4243). Two
    // reads must match. The pinned checkout is not modified.
    const uint MarkerProbeUserData = 4244u;
    const float MarkerProbeRayUp = 2.0f;
    const float MarkerProbeRayMax = 10.0f;
    const int MarkerFilledMaxBodies = 16;

    static string AvatarMarkerText()
    {
        string first = CaptureAvatarMarker();
        string second = CaptureAvatarMarker();
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("avatar-marker recording differed between two reads");
        return first;
    }

    static string CaptureAvatarMarker()
    {
        NativeIdentity native = RequireAnchor();
        var text = new StringBuilder();
        text.Append("format 1\n");
        text.Append("channel backend\n");
        text.Append("scenario avatar-marker\n");
        text.Append("baseline ").Append(Baseline).Append('\n');
        text.Append("source JoltPhysicsBackend.cs 3084-3123\n");
        text.Append("source_refusal JoltPhysicsBackend.cs 3099-3105\n");
        text.Append("source_query JoltPhysicsBackend.cs 4931-4934\n");
        text.Append("source_state JoltPhysicsBackend.cs 2996-3018\n");
        text.Append("source_stats IPhysicsBackend.cs 534-539\n");
        text.Append("native_file ").Append(native.File).Append('\n');
        text.Append("native_size ").Append(native.Bytes.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("native_sha256 ").Append(native.Sha256).Append('\n');
        text.Append("native_rid ").Append(native.Rid).Append('\n');
        text.Append("native_origin ").Append(native.Origin).Append('\n');
        CharacterDesc desc = CharacterDesc.Default;
        desc.Position = new Num.Vector3(128f, 128f, 30f);
        desc.UserData = MarkerProbeUserData;
        AppendPushDesc(text, desc);
        Num.Vector3 origin = desc.Position + new Num.Vector3(0f, 0f, MarkerProbeRayUp);
        Num.Vector3 direction = new Num.Vector3(0f, 0f, -1f);
        text.Append("ray_origin ")
            .Append(F(origin.X)).Append(' ').Append(F(origin.Y)).Append(' ').Append(F(origin.Z)).Append('\n');
        text.Append("ray_dir ")
            .Append(F(direction.X)).Append(' ').Append(F(direction.Y)).Append(' ').Append(F(direction.Z)).Append('\n');
        text.Append("ray_max ").Append(F(MarkerProbeRayMax)).Append('\n');
        AppendMarkerOpenCase(text, desc, origin, direction);
        AppendMarkerFilledCase(text, desc, origin, direction);
        ConfirmLoaded(native);
        return text.ToString().Replace("\r\n", "\n");
    }

    static void AppendMarkerOpenCase(StringBuilder text, CharacterDesc desc, Num.Vector3 origin, Num.Vector3 direction)
    {
        var settings = PhysicsBackendSettings.Default;
        var backend = new JoltPhysicsBackend();
        try
        {
            backend.Initialize(settings);
            CharacterId id = backend.CreateCharacter(desc);
            if (!id.IsValid)
                throw new InvalidOperationException("the open-case character was refused");
            object rec = CharacterRecordOf(backend, id);
            uint markerBodyId = (uint)Member(rec, "MarkerBodyId");
            if (markerBodyId == 0)
                throw new InvalidOperationException("the open-case bind left no marker");
            object markerRecord = Member(rec, "MarkerRecord");
            uint markerHandle = (uint)Member(markerRecord, "Handle");
            if (!backend.TryGetBodyState(new BodyId(markerHandle), out BodyState marker))
                throw new InvalidOperationException("the open-case marker body state is missing");
            RayHit[] hits = new RayHit[4];
            int avatarRays = backend.RayCastAll(origin, direction, MarkerProbeRayMax, QueryFilter.Avatar, hits);
            RayHit[] plain = new RayHit[4];
            int plainRays = backend.RayCastAll(
                origin, direction, MarkerProbeRayMax,
                QueryFilter.Static | QueryFilter.Dynamic | QueryFilter.Terrain, plain);
            text.Append("case open\n");
            LineCount(text, "  max_bodies", settings.MaxBodies);
            text.Append("  character_valid 1\n");
            text.Append("  marker_body ").Append(markerBodyId.ToString("X8")).Append('\n');
            text.Append("  marker_handle ").Append(markerHandle.ToString(CultureInfo.InvariantCulture)).Append('\n');
            text.Append("  marker_layer ").Append(Member(markerRecord, "Layer").ToString()).Append('\n');
            text.Append("  marker_motion ").Append(Member(markerRecord, "MotionType").ToString()).Append('\n');
            text.Append("  marker_user_data ")
                .Append(((uint)Member(markerRecord, "UserData")).ToString(CultureInfo.InvariantCulture)).Append('\n');
            text.Append("  marker_wants_contact_events ")
                .Append(AvatarCapture.Bit((bool)Member(markerRecord, "WantsContactEvents"))).Append('\n');
            text.Append("  marker_is_character ")
                .Append(AvatarCapture.Bit((bool)Member(markerRecord, "IsCharacterMarker"))).Append('\n');
            text.Append("  marker_state_user_data ")
                .Append(marker.UserData.ToString(CultureInfo.InvariantCulture)).Append('\n');
            text.Append("  marker_state_position ")
                .Append(F(marker.Position.X)).Append(' ')
                .Append(F(marker.Position.Y)).Append(' ')
                .Append(F(marker.Position.Z)).Append('\n');
            text.Append("  avatar_rays ").Append(avatarRays.ToString(CultureInfo.InvariantCulture)).Append('\n');
            foreach (RayHit hit in hits.Take(avatarRays))
            {
                text.Append("  hit ")
                    .Append(hit.Body.Value.ToString(CultureInfo.InvariantCulture)).Append(' ')
                    .Append(hit.UserData.ToString(CultureInfo.InvariantCulture)).Append(' ')
                    .Append(F(hit.Distance)).Append(' ')
                    .Append(F(hit.Point.Z)).Append(' ')
                    .Append(F(hit.Normal.Z)).Append('\n');
            }
            text.Append("  plain_rays ").Append(plainRays.ToString(CultureInfo.InvariantCulture)).Append('\n');
        }
        finally
        {
            backend.Dispose();
        }
    }

    static void AppendMarkerFilledCase(StringBuilder text, CharacterDesc desc, Num.Vector3 origin, Num.Vector3 direction)
    {
        var settings = PhysicsBackendSettings.Default;
        settings.MaxBodies = MarkerFilledMaxBodies;
        var backend = new JoltPhysicsBackend();
        try
        {
            backend.Initialize(settings);
            ShapeId box = backend.CreateBoxShape(new Num.Vector3(0.5f));
            for (int i = 0; i < MarkerFilledMaxBodies; i++)
            {
                BodyDesc fill = BodyDesc.Default;
                fill.Shape = box;
                fill.Position = new Num.Vector3(10f + i * 2f, 10f, 10f);
                if (!backend.CreateBody(fill).IsValid)
                    throw new InvalidOperationException("the filled case's fill was refused");
            }
            PhysicsCapacityStats before = backend.GetCapacityStats();
            if (before.BodyCreateFailures != 0 || before.LiveBodyCount != MarkerFilledMaxBodies)
                throw new InvalidOperationException("the filled case did not start full and clean");
            // The policy under test (3099-3105): the full table refuses only
            // the marker, so a character refused here is a discovery, not a
            // recording, and the run must say so.
            CharacterId id = backend.CreateCharacter(desc);
            if (!id.IsValid)
                throw new InvalidOperationException("the full table refused the character itself");
            PhysicsCapacityStats after = backend.GetCapacityStats();
            object rec = CharacterRecordOf(backend, id);
            uint markerBodyId = (uint)Member(rec, "MarkerBodyId");
            FieldInfo markerField = rec.GetType().GetField("MarkerRecord", Inst)
                ?? throw new InvalidOperationException("MarkerRecord is missing");
            bool hasRecord = markerField.GetValue(rec) != null;
            RayHit[] hits = new RayHit[4];
            int avatarRays = backend.RayCastAll(origin, direction, MarkerProbeRayMax, QueryFilter.Avatar, hits);
            text.Append("case filled\n");
            LineCount(text, "  max_bodies", settings.MaxBodies);
            LineCount(text, "  filled", MarkerFilledMaxBodies);
            text.Append("  character_valid 1\n");
            text.Append("  marker_body ").Append(markerBodyId.ToString("X8")).Append('\n');
            text.Append("  marker_record ").Append(hasRecord ? "1" : "0").Append('\n');
            LineCount(text, "  failures_before", before.BodyCreateFailures);
            LineCount(text, "  failures_after", after.BodyCreateFailures);
            LineCount(text, "  live_before", before.LiveBodyCount);
            LineCount(text, "  live_after", after.LiveBodyCount);
            text.Append("  avatar_rays ").Append(avatarRays.ToString(CultureInfo.InvariantCulture)).Append('\n');
        }
        finally
        {
            backend.Dispose();
        }
    }

    // The character record a create left behind, through the backend's own
    // table — the reflection the mass and push probes inline.
    static object CharacterRecordOf(JoltPhysicsBackend backend, CharacterId id)
    {
        object table = Member(backend, "_characters");
        MethodInfo tryGet = table.GetType().GetMethod("TryGet", Inst)
            ?? throw new InvalidOperationException("character TryGet is missing");
        object[] args = { id.Value, null };
        if (tryGet.Invoke(table, args) is not bool found || !found || args[1] == null)
            throw new InvalidOperationException("the character record is missing");
        return args[1];
    }

    // Q151 (P3.14e), the avatar size. Like avatar-marker and avatar-mass this
    // drives the pinned backend directly — no scenario, no terrain, no stepping
    // — but the sender is the pinned actor, not the oracle: a real
    // `JoltCharacter` built by reflection against a real `JoltPhysicsBackend`,
    // its `Size` property set through the pin's own setter
    // (`JoltCharacter.cs` 391-407), which is what `PhysicsActor.setAvatarSize`
    // (`PhysicsActor.cs` 243-248) reaches from `ScenePresence.cs` 2227. The
    // setter is the whole row: the non-finite guard (396), the same-size return
    // (397), `CapsuleFromSize` (399, over 115-121), `MassFor` (400, over
    // 125-145) and the two backend calls it makes (403-404) —
    // `SetCharacterMass` (3904-3912), which stores the record's mass and
    // nothing else, and `SetCharacterShape` (3867-3902), which rebuilds the
    // capsule under `CharacterShapeMaxPenetrationDepth` (3862-3865,
    // `float.MaxValue`: at that depth the swap touches no allocator), lets the
    // old shape pair go, re-shapes the query marker on the same body id
    // (3890-3892) and rebuilds the controller when the supporting radius moved
    // (3893-3894, over 3917-3932).
    //
    // Five cases, each on its own backend so no ray can see another avatar.
    // Every case carries one ray straight down the axis and one or two off
    // axes, all from `ray_up` above the centre and all within `ray_max`, cast
    // before the change and after it:
    //
    //   - `shrink`, radius 0.45 to 0.225: the record's new descriptor and the
    //     new mass, the marker's body id unchanged with the new shape on it,
    //     the controller rebuilt. The off-axis ray sits 0.10 m inside the old
    //     radius and 0.125 m outside the new one, so it hits before and misses
    //     after — the old shape is gone, not merely joined;
    //   - `grow`, radius 0.225 to 0.6: the same three the other way round. Its
    //     off-axis ray sits 0.175 m outside the old radius and 0.2 m inside the
    //     new one, so it misses before and hits after — the query at the new
    //     radius;
    //   - `radius-kept`, the footprint unchanged and only the height moved
    //     (0.65 to 0.35 of cylinder half-height): the supporting radius does
    //     not move, so `SetCharacterShape`'s replacement does not run and
    //     `SetCharacterMass`'s comment holds (3910) — the record carries the
    //     new mass and the controller keeps the old one until its next step
    //     (4260-4262). This is the case that tells "the record's mass was
    //     stored" from "the controller was given the mass";
    //   - `floor`, a 0.1 m footprint against a 0.45 m one: `CapsuleFromSize`'s
    //     0.2 m floor, so the recorded radius is exactly 0.2 and the off-axis
    //     ray at 0.15 m still hits — the unclamped 0.05 m radius would miss
    //     it. The 0.3 m ray hits before and misses after;
    //   - `same`, the control: setting the size the actor already holds
    //     forwards nothing (397), so the record, the controller, both shapes
    //     and every ray are untouched. A recording that could not tell a
    //     change from no change would not prove the setter ran at all.
    //
    // The descriptor's user data continues the backend-probe series (the
    // marker probe runs 4244). Two reads must match. The pinned checkout is
    // not modified.
    const uint SizeProbeUserData = 4245u;
    const float SizeProbeRayUp = 2.0f;
    const float SizeProbeRayMax = 10.0f;
    const float SizeProbeX = 128f;
    const float SizeProbeY = 128f;
    const float SizeProbeZ = 30f;

    static string AvatarSizeText()
    {
        string first = CaptureAvatarSize();
        string second = CaptureAvatarSize();
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("avatar-size recording differed between two reads");
        return first;
    }

    static string CaptureAvatarSize()
    {
        NativeIdentity native = RequireAnchor();
        var text = new StringBuilder();
        text.Append("format 1\n");
        text.Append("channel backend\n");
        text.Append("scenario avatar-size\n");
        text.Append("baseline ").Append(Baseline).Append('\n');
        text.Append("source JoltCharacter.cs 391-407\n");
        text.Append("source_capsule JoltCharacter.cs 115-121\n");
        text.Append("source_mass JoltCharacter.cs 125-145\n");
        text.Append("source_shape JoltPhysicsBackend.cs 3867-3902\n");
        text.Append("source_mass_store JoltPhysicsBackend.cs 3904-3912\n");
        text.Append("source_replace JoltPhysicsBackend.cs 3917-3932\n");
        text.Append("source_penetration JoltPhysicsBackend.cs 3862-3865\n");
        text.Append("source_actor PhysicsActor.cs 243-248\n");
        text.Append("source_caller ScenePresence.cs 2227\n");
        text.Append("native_file ").Append(native.File).Append('\n');
        text.Append("native_size ").Append(native.Bytes.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("native_sha256 ").Append(native.Sha256).Append('\n');
        text.Append("native_rid ").Append(native.Rid).Append('\n');
        text.Append("native_origin ").Append(native.Origin).Append('\n');
        text.Append("user_data ").Append(SizeProbeUserData.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("ray_up ").Append(F(SizeProbeRayUp)).Append('\n');
        text.Append("ray_max ").Append(F(SizeProbeRayMax)).Append('\n');
        AppendSizeCase(text, "shrink",
            new Num.Vector3(0.9f, 0.9f, 2.2f), new Num.Vector3(0.45f, 0.6f, 2.1f), new[] { 0.35f });
        AppendSizeCase(text, "grow",
            new Num.Vector3(0.45f, 0.6f, 2.1f), new Num.Vector3(1.2f, 1.2f, 2.4f), new[] { 0.4f });
        AppendSizeCase(text, "radius-kept",
            new Num.Vector3(0.9f, 0.9f, 2.2f), new Num.Vector3(0.9f, 0.9f, 1.6f), new[] { 0.35f });
        AppendSizeCase(text, "floor",
            new Num.Vector3(0.9f, 0.9f, 2.2f), new Num.Vector3(0.1f, 0.3f, 1.8f), new[] { 0.3f, 0.15f });
        AppendSizeCase(text, "same",
            new Num.Vector3(0.9f, 0.9f, 2.2f), new Num.Vector3(0.9f, 0.9f, 2.2f), new[] { 0.35f });
        ConfirmLoaded(native);
        return text.ToString().Replace("\r\n", "\n");
    }

    // One case: a backend, an actor created at `from`, the rays cast, the
    // actor's `Size` set to `to` through the pin's own setter, the same rays
    // cast again, and both halves of every read written out.
    static void AppendSizeCase(
        StringBuilder text,
        string name,
        Num.Vector3 from,
        Num.Vector3 to,
        float[] offsets)
    {
        var settings = PhysicsBackendSettings.Default;
        var backend = new JoltPhysicsBackend();
        try
        {
            backend.Initialize(settings);
            Type actorType = SizeProbeActorType();
            object actor = NewSizeActor(actorType, backend, from);
            CharacterId id = (CharacterId)ActorValue(actorType, actor, "_character");
            if (!id.IsValid)
                throw new InvalidOperationException(name + " case character was refused");
            object rec = CharacterRecordOf(backend, id);
            object controller = Member(rec, "Character");
            object standing = Member(rec, "StandingShape");
            object innerCapsule = Member(rec, "InnerCapsule");
            Num.Vector3 centre = new Num.Vector3(SizeProbeX, SizeProbeY, SizeProbeZ);
            Num.Vector3 direction = new Num.Vector3(0f, 0f, -1f);

            // The axis ray first, then one per offset, each straight down from
            // `ray_up` above the centre.
            var origins = new List<Num.Vector3> { centre + new Num.Vector3(0f, 0f, SizeProbeRayUp) };
            foreach (float offset in offsets)
                origins.Add(centre + new Num.Vector3(offset, 0f, SizeProbeRayUp));

            text.Append("case ").Append(name).Append('\n');
            AppendVec(text, "  size_from", from);
            AppendVec(text, "  size_to", to);
            // The tuning the create carried: the record's own copies of the
            // descriptor's fields, and the one field the record does not keep
            // (`Friction`), from the pin's default the actor starts from.
            text.Append("  slope ").Append(F((float)Member(rec, "MaxSlopeAngle"))).Append('\n');
            text.Append("  step_height ").Append(F((float)Member(rec, "StepHeight"))).Append('\n');
            text.Append("  push_strength ").Append(F((float)Member(rec, "PushStrength"))).Append('\n');
            text.Append("  jump_speed ").Append(F((float)Member(rec, "JumpSpeed"))).Append('\n');
            text.Append("  friction ").Append(F(CharacterDesc.Default.Friction)).Append('\n');
            text.Append("  wants_contact_events ")
                .Append(AvatarCapture.Bit((bool)Member(rec, "WantsContactEvents"))).Append('\n');
            object markerRecord = Member(rec, "MarkerRecord");
            // The descriptor's position and orientation as the backend stored
            // them on the marker body (2996-3018), which is what a port has to
            // create its character with for the rays below to mean the same
            // thing: the body was created there and nothing steps it.
            uint markerHandle = (uint)Member(markerRecord, "Handle");
            if (!backend.TryGetBodyState(new BodyId(markerHandle), out BodyState marker))
                throw new InvalidOperationException(name + " case marker body state is missing");
            text.Append("  desc_position ")
                .Append(F(marker.Position.X)).Append(' ').Append(F(marker.Position.Y)).Append(' ').Append(F(marker.Position.Z)).Append('\n');
            text.Append("  desc_orientation ")
                .Append(F(marker.Orientation.X)).Append(' ').Append(F(marker.Orientation.Y)).Append(' ')
                .Append(F(marker.Orientation.Z)).Append(' ').Append(F(marker.Orientation.W)).Append('\n');
            text.Append("  marker_layer ").Append(Member(markerRecord, "Layer").ToString()).Append('\n');
            text.Append("  marker_motion ").Append(Member(markerRecord, "MotionType").ToString()).Append('\n');
            for (int i = 0; i < origins.Count; i++)
            {
                text.Append("  ray ").Append(i.ToString(CultureInfo.InvariantCulture)).Append(' ');
                AppendVecWords(text, origins[i]);
                text.Append(' ');
                AppendVecWords(text, direction);
                text.Append('\n');
            }
            AppendSizeState(text, "before", actorType, actor, rec);
            AppendSizeRays(text, "before", backend, origins, direction);

            // The change itself: the actor's own setter, nothing assembled here.
            SetActorSize(actorType, actor, to);

            AppendSizeState(text, "after", actorType, actor, rec);
            text.Append("  after_controller_replaced ")
                .Append(AvatarCapture.Bit(!ReferenceEquals(controller, Member(rec, "Character")))).Append('\n');
            text.Append("  after_shapes_replaced ")
                .Append(AvatarCapture.Bit(
                    !ReferenceEquals(standing, Member(rec, "StandingShape"))
                    || !ReferenceEquals(innerCapsule, Member(rec, "InnerCapsule")))).Append('\n');
            AppendSizeRays(text, "after", backend, origins, direction);
        }
        finally
        {
            backend.Dispose();
        }
    }

    // The record's and the actor's own state after one phase: the descriptor
    // the record carries, the mass the record carries, the mass the controller
    // carries, the actor's three copies of the size, the stand half the
    // terrain lift reads, and the marker's body and handle.
    static void AppendSizeState(StringBuilder text, string prefix, Type actorType, object actor, object rec)
    {
        object controller = Member(rec, "Character");
        text.Append("  ").Append(prefix).Append("_half_height ")
            .Append(F((float)Member(rec, "CapsuleHalfHeight"))).Append('\n');
        text.Append("  ").Append(prefix).Append("_radius ")
            .Append(F((float)Member(rec, "CapsuleRadius"))).Append('\n');
        text.Append("  ").Append(prefix).Append("_support_radius ")
            .Append(F((float)Member(rec, "SupportRadius"))).Append('\n');
        // The supporting plane the controller was built over (3176-3177), from
        // the pin's own `SupportRadiusOf` invoked and negated — the way the
        // avatar-stand recording sources its `settings_plane_distance` — so a
        // port's native plane compares against a pin-sourced number and not
        // against a formula this file mirrors.
        text.Append("  ").Append(prefix).Append("_plane_distance ")
            .Append(F(-SupportRadiusOf((float)Member(rec, "CapsuleRadius")))).Append('\n');
        text.Append("  ").Append(prefix).Append("_rec_mass ")
            .Append(F((float)Member(rec, "Mass"))).Append('\n');
        text.Append("  ").Append(prefix).Append("_ctrl_mass ")
            .Append(F((float)Member(controller, "Mass"))).Append('\n');
        text.Append("  ").Append(prefix).Append("_actor_half_height ")
            .Append(F((float)ActorValue(actorType, actor, "_capsuleHalfHeight"))).Append('\n');
        text.Append("  ").Append(prefix).Append("_actor_radius ")
            .Append(F((float)ActorValue(actorType, actor, "_capsuleRadius"))).Append('\n');
        text.Append("  ").Append(prefix).Append("_actor_mass ")
            .Append(F((float)ActorValue(actorType, actor, "_mass"))).Append('\n');
        text.Append("  ").Append(prefix).Append("_stand_half ")
            .Append(F((float)ActorValue(actorType, actor, "StandHalf"))).Append('\n');
        AppendActorSize(text, prefix, actorType, actor);
        text.Append("  ").Append(prefix).Append("_marker_body ")
            .Append(((uint)Member(rec, "MarkerBodyId")).ToString("X8")).Append('\n');
        object markerRecord = Member(rec, "MarkerRecord");
        text.Append("  ").Append(prefix).Append("_marker_handle ")
            .Append(((uint)Member(markerRecord, "Handle")).ToString(CultureInfo.InvariantCulture)).Append('\n');
    }

    static void AppendActorSize(StringBuilder text, string prefix, Type actorType, object actor)
    {
        // `_size` is the actor's own vector: `PhysicsActor` speaks
        // OpenMetaverse while the backend speaks System.Numerics, so its three
        // floats are written here and not through the backend's formatter.
        Vector3 size = (Vector3)ActorValue(actorType, actor, "_size");
        text.Append("  ").Append(prefix).Append("_actor_size ")
            .Append(F(size.X)).Append(' ').Append(F(size.Y)).Append(' ').Append(F(size.Z)).Append('\n');
    }

    // Every ray of one phase, through the backend's own cast and the same
    // Avatar filter `QueryFilterAllows` (4931-4934) arms, so a hit is the
    // marker body and nothing else.
    static void AppendSizeRays(
        StringBuilder text,
        string prefix,
        JoltPhysicsBackend backend,
        List<Num.Vector3> origins,
        Num.Vector3 direction)
    {
        for (int i = 0; i < origins.Count; i++)
        {
            RayHit[] hits = new RayHit[8];
            int count = backend.RayCastAll(origins[i], direction, SizeProbeRayMax, QueryFilter.Avatar, hits);
            text.Append("  ").Append(prefix).Append("_rays_").Append(i.ToString(CultureInfo.InvariantCulture))
                .Append(' ').Append(count.ToString(CultureInfo.InvariantCulture)).Append('\n');
            for (int h = 0; h < count; h++)
            {
                text.Append("  ").Append(prefix).Append("_hit_").Append(i.ToString(CultureInfo.InvariantCulture))
                    .Append(' ').Append(hits[h].Body.Value.ToString(CultureInfo.InvariantCulture)).Append(' ')
                    .Append(hits[h].UserData.ToString(CultureInfo.InvariantCulture)).Append(' ')
                    .Append(F(hits[h].Distance)).Append(' ')
                    .Append(F(hits[h].Point.Z)).Append(' ')
                    .Append(F(hits[h].Normal.Z)).Append('\n');
            }
        }
    }

    static Type SizeProbeActorType() =>
        typeof(JoltScene).Assembly.GetType("OpenSim.Region.PhysicsModules.Jolt.JoltCharacter", true);

    // `SupportRadiusOf` (`JoltPhysicsBackend.cs` 3170), invoked on the pin:
    // the radius the controller's supporting plane is built from, and the
    // field `SetCharacterShape` compares at 3893 to decide on the rebuild.
    static float SupportRadiusOf(float capsuleRadius) =>
        (float)typeof(JoltPhysicsBackend)
            .GetMethod(
                "SupportRadiusOf",
                BindingFlags.Static | BindingFlags.Public | BindingFlags.NonPublic)!
            .Invoke(null, new object[] { capsuleRadius })!;

    // The actor the pin's own `AddAvatar` builds: the nine-parameter internal
    // constructor (`JoltCharacter.cs` 93-94) against the live backend, with a
    // default `JoltScene` for the one module field the create reads
    // (`AvatarJumpSpeed`, 163). The scene is not initialised, as the file
    // oracle's is.
    static object NewSizeActor(Type actorType, JoltPhysicsBackend backend, Num.Vector3 size)
    {
        ConstructorInfo ctor = actorType
            .GetConstructors(BindingFlags.Instance | BindingFlags.NonPublic)
            .Single(candidate => candidate.GetParameters().Length == 9);
        ParameterInfo[] parameters = ctor.GetParameters();
        var scene = new JoltScene();
        typeof(JoltScene).GetField("_regionSizeX", BindingFlags.Instance | BindingFlags.NonPublic)!.SetValue(scene, 256);
        typeof(JoltScene).GetField("_regionSizeY", BindingFlags.Instance | BindingFlags.NonPublic)!.SetValue(scene, 256);
        object[] args = new object[9];
        args[0] = scene;
        args[1] = backend;
        args[2] = SizeProbeUserData;
        args[3] = "Size Probe";
        args[4] = Activator.CreateInstance(parameters[4].ParameterType, SizeProbeX, SizeProbeY, SizeProbeZ)!;
        args[5] = Activator.CreateInstance(parameters[5].ParameterType, size.X, size.Y, size.Z)!;
        args[6] = 0f;
        args[7] = false;
        args[8] = false;
        try
        {
            return ctor.Invoke(args);
        }
        catch (TargetInvocationException exception)
        {
            throw exception.InnerException ?? exception;
        }
    }

    static void SetActorSize(Type actorType, object actor, Num.Vector3 size)
    {
        PropertyInfo property = actorType.GetProperty("Size", BindingFlags.Instance | BindingFlags.Public)
            ?? throw new InvalidOperationException("JoltCharacter.Size is missing");
        property.SetValue(actor, Activator.CreateInstance(property.PropertyType, size.X, size.Y, size.Z)!);
    }

    static object ActorValue(Type actorType, object actor, string name)
    {
        PropertyInfo property = actorType.GetProperty(
            name, BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic);
        if (property != null)
            return property.GetValue(actor)!;
        FieldInfo field = actorType.GetField(name, BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic)
            ?? throw new InvalidOperationException(name + " is missing on JoltCharacter");
        return field.GetValue(actor)!;
    }

    static void AppendVec(StringBuilder text, string key, Num.Vector3 value)
    {
        text.Append(key).Append(' ');
        AppendVecWords(text, value);
        text.Append('\n');
    }

    static void AppendVecWords(StringBuilder text, Num.Vector3 value)
    {
        text.Append(F(value.X)).Append(' ').Append(F(value.Y)).Append(' ').Append(F(value.Z));
    }

    // The push knobs the probe runs under, set explicitly and written into the
    // header from the same values, so every header line describes the run that
    // produced it (the push-box rule). The pin's defaults are 100 m/s and 5
    // m/s per second (IPhysicsBackend.cs 1162-1170); the probe runs small so
    // the cap and the quadratic branch are observable, and the zero and NaN
    // runs cover the early return the guard itself takes.
    const float PushProbeCap = 5f;
    const float PushProbeRecovery = 2f;
    const float PushProbeDt = 0.5f;

    static string CaptureAvatarPushes()
    {
        NativeIdentity native = RequireAnchor();
        var text = new StringBuilder();
        text.Append("format 1\n");
        text.Append("channel backend\n");
        text.Append("scenario avatar-pushes\n");
        text.Append("baseline ").Append(Baseline).Append('\n');
        text.Append("source JoltPhysicsBackend.cs 4031-4062\n");
        text.Append("source_record JoltPhysicsBackend.cs 5553-5559\n");
        text.Append("source_settings IPhysicsBackend.cs 1159-1170\n");
        text.Append("native_file ").Append(native.File).Append('\n');
        text.Append("native_size ").Append(native.Bytes.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("native_sha256 ").Append(native.Sha256).Append('\n');
        text.Append("native_rid ").Append(native.Rid).Append('\n');
        text.Append("native_origin ").Append(native.Origin).Append('\n');
        text.Append("dt ").Append(F(PushProbeDt)).Append('\n');
        // The descriptor every run creates its character from: the pin's own
        // defaults with the position and the user data set here, recorded in
        // full so the run is described by its own header. `ApplyPushes` reads
        // none of it — the record's four push fields and the two settings are
        // all it touches — but the character has to exist for the record to.
        CharacterDesc desc = CharacterDesc.Default;
        desc.Position = new Num.Vector3(128f, 128f, 30f);
        desc.UserData = 4242u;
        AppendPushDesc(text, desc);
        AppendPushRun(text, "cap", desc, PushProbeCap, true);
        AppendPushRun(text, "zero", desc, 0f, false);
        AppendPushRun(text, "nan", desc, float.NaN, false);
        ConfirmLoaded(native);
        return text.ToString().Replace("\r\n", "\n");
    }

    static void AppendPushDesc(StringBuilder text, CharacterDesc desc)
    {
        text.Append("desc_position ")
            .Append(F(desc.Position.X)).Append(' ').Append(F(desc.Position.Y)).Append(' ').Append(F(desc.Position.Z)).Append('\n');
        text.Append("desc_orientation ")
            .Append(F(desc.Orientation.X)).Append(' ').Append(F(desc.Orientation.Y)).Append(' ')
            .Append(F(desc.Orientation.Z)).Append(' ').Append(F(desc.Orientation.W)).Append('\n');
        text.Append("desc_half_height ").Append(F(desc.CapsuleHalfHeight)).Append('\n');
        text.Append("desc_radius ").Append(F(desc.CapsuleRadius)).Append('\n');
        text.Append("desc_mass ").Append(F(desc.Mass)).Append('\n');
        text.Append("desc_friction ").Append(F(desc.Friction)).Append('\n');
        text.Append("desc_max_slope ").Append(F(desc.MaxSlopeAngle)).Append('\n');
        text.Append("desc_step_height ").Append(F(desc.StepHeight)).Append('\n');
        text.Append("desc_push_strength ").Append(F(desc.PushStrength)).Append('\n');
        text.Append("desc_jump_speed ").Append(F(desc.JumpSpeed)).Append('\n');
        text.Append("desc_wants_contact_events ").Append(AvatarCapture.Bit(desc.WantsContactEvents)).Append('\n');
        text.Append("desc_user_data ").Append(desc.UserData.ToString(CultureInfo.InvariantCulture)).Append('\n');
    }

    static void AppendPushRun(StringBuilder text, string name, CharacterDesc desc, float cap, bool full)
    {
        var settings = PhysicsBackendSettings.Default;
        settings.AvatarPushMaxSpeed = cap;
        settings.AvatarPushRecovery = PushProbeRecovery;
        var backend = new JoltPhysicsBackend();
        try
        {
            backend.Initialize(settings);
            CharacterId id = backend.CreateCharacter(desc);
            if (!id.IsValid)
                throw new InvalidOperationException(name + " cap character was refused");
            object table = Member(backend, "_characters");
            MethodInfo tryGet = table.GetType().GetMethod("TryGet", Inst)
                ?? throw new InvalidOperationException("character TryGet is missing");
            object[] args = { id.Value, null };
            if (tryGet.Invoke(table, args) is not bool found || !found || args[1] == null)
                throw new InvalidOperationException(name + " cap character record is missing");
            object rec = args[1];
            MethodInfo apply = typeof(JoltPhysicsBackend)
                    .GetMethod("ApplyPushes", BindingFlags.Instance | BindingFlags.NonPublic)
                ?? throw new InvalidOperationException("ApplyPushes is missing");
            text.Append("run ").Append(name).Append('\n');
            text.Append("  push_max_speed ").Append(F(cap)).Append('\n');
            text.Append("  push_recovery ").Append(F(PushProbeRecovery)).Append('\n');
            if (full)
            {
                // The quadratic's root, separated: the pin takes the square
                // root of the clamped discriminant only (4052), so the aligned
                // and the opposed pushes land the after-speed exactly on the
                // cap; a root that squares the whole numerator lands past it
                // (clamped to t = 1) instead.
                AppendPushVector(text, "cap-hit", false, new Num.Vector3(3f, 0f, 0f), new Num.Vector3(4f, 0f, 0f), 1f, Num.Vector3.Zero, rec, apply, backend);
                AppendPushVector(text, "cap-hit-opposed", false, new Num.Vector3(-3f, 0f, 0f), new Num.Vector3(9f, 0f, 0f), 5f, Num.Vector3.Zero, rec, apply, backend);
                // Already faster than the cap: a push slows it (t clamps to 0)
                // and never speeds it up (4036-4037).
                AppendPushVector(text, "above-cap-slow-only", false, new Num.Vector3(10f, 0f, 0f), new Num.Vector3(1f, 0f, 0f), 5f, Num.Vector3.Zero, rec, apply, backend);
                // Flying: `before` is the carried push on all three axes, and
                // the return adds it to the full velocity (4054-4058).
                AppendPushVector(text, "flying", true, new Num.Vector3(3f, 0f, 0f), new Num.Vector3(4f, 0f, 0f), 1f, new Num.Vector3(1f, 2f, -3f), rec, apply, backend);
                // Walking: `before` takes the vertical velocity (4042), and the
                // return keeps the after-vector's Z, the controller's own (4060).
                AppendPushVector(text, "ground-vertical", false, Num.Vector3.Zero, new Num.Vector3(6f, 0f, 0f), 5f, new Num.Vector3(0f, 0f, -2f), rec, apply, backend);
                // Under the cap: no quadratic, and the allowance refills by the
                // recovery times the step (4040).
                AppendPushVector(text, "within-limit", false, new Num.Vector3(1f, 0f, 0f), new Num.Vector3(1f, 0f, 0f), 0.25f, Num.Vector3.Zero, rec, apply, backend);
                // The refill stops at the cap (4040).
                AppendPushVector(text, "allowance-cap", false, Num.Vector3.Zero, Num.Vector3.Zero, 4.75f, Num.Vector3.Zero, rec, apply, backend);
                // A small positive cross term: the two roots differ inside the
                // clamp, so the branch's bits separate without a cap hit.
                AppendPushVector(text, "slow-cross", false, new Num.Vector3(1f, 0f, 0f), new Num.Vector3(0.1f, 6f, 0f), 5f, Num.Vector3.Zero, rec, apply, backend);
            }
            else
            {
                // The early return (4034-4039): the pushes are cleared, the
                // allowance is not refilled and the velocity passes through.
                AppendPushVector(text, "early-return", false, new Num.Vector3(3f, 0f, 0f), new Num.Vector3(4f, 0f, 0f), 1f, new Num.Vector3(1f, 2f, 3f), rec, apply, backend);
            }
        }
        finally
        {
            backend.Dispose();
        }
    }

    static void AppendPushVector(
        StringBuilder text,
        string name,
        bool flying,
        Num.Vector3 push,
        Num.Vector3 pending,
        float allowance,
        Num.Vector3 vel,
        object rec,
        MethodInfo apply,
        JoltPhysicsBackend backend)
    {
        // The four record fields the call reads and writes (5553-5559), set
        // before the call so every vector stands alone.
        SetPushField(rec, "Flying", flying);
        SetPushField(rec, "Push", push);
        SetPushField(rec, "PendingPush", pending);
        SetPushField(rec, "PushAllowance", allowance);
        Num.Vector3 outVel = (Num.Vector3)apply.Invoke(backend, new object[] { rec, vel, PushProbeDt });
        Num.Vector3 outPush = (Num.Vector3)Member(rec, "Push");
        Num.Vector3 outPending = (Num.Vector3)Member(rec, "PendingPush");
        float outAllowance = (float)Member(rec, "PushAllowance");
        text.Append("  vector ").Append(name).Append('\n');
        text.Append("    flying ").Append(AvatarCapture.Bit(flying)).Append('\n');
        text.Append("    push ").Append(F(push.X)).Append(' ').Append(F(push.Y)).Append(' ').Append(F(push.Z)).Append('\n');
        text.Append("    pending ").Append(F(pending.X)).Append(' ').Append(F(pending.Y)).Append(' ').Append(F(pending.Z)).Append('\n');
        text.Append("    allowance ").Append(F(allowance)).Append('\n');
        text.Append("    vel ").Append(F(vel.X)).Append(' ').Append(F(vel.Y)).Append(' ').Append(F(vel.Z)).Append('\n');
        text.Append("    out_vel ").Append(F(outVel.X)).Append(' ').Append(F(outVel.Y)).Append(' ').Append(F(outVel.Z)).Append('\n');
        text.Append("    out_push ").Append(F(outPush.X)).Append(' ').Append(F(outPush.Y)).Append(' ').Append(F(outPush.Z)).Append('\n');
        text.Append("    out_pending ").Append(F(outPending.X)).Append(' ').Append(F(outPending.Y)).Append(' ').Append(F(outPending.Z)).Append('\n');
        text.Append("    out_allowance ").Append(F(outAllowance)).Append('\n');
    }

    static void SetPushField(object record, string name, object value)
    {
        FieldInfo field = record.GetType().GetField(name, BindingFlags.Instance | BindingFlags.Public)
            ?? throw new InvalidOperationException(name + " is missing");
        field.SetValue(record, value);
    }

    // `buoyancy` sets an attachment's buoyancy on the actor after the scenario's
    // own Setup, for a scenario that does not set one. Core hands a worn
    // attachment's llSetBuoyancy to the wearer's scene as
    // `SetAttachmentBuoyancy` (ScenePresence.cs 6345-6357), which sets the
    // actor's `Buoyancy` (6355); `JoltCharacter.Buoyancy` (510-520) stores it
    // and forwards it to `SetCharacterBuoyancy` (JoltPhysicsBackend.cs
    // 4428-4434), which refuses a non-finite value and otherwise writes the
    // record's `Buoyancy` (5567). The recording writes that field as
    // `desc_buoyancy`, read from the record while the run is alive.
    // Q148 (P3.14b): the slope parameter. A scenario that takes a slope runs
    // at `HarnessOptions.SlopeDeg` when one is given (Harness.cs 1842 reads
    // `o.SlopeDeg ?? sc.Slopes[0]`), which is how the row's walkable and steep
    // slope channels run the harness's own avatar-stand at 15 and 60 degrees
    // without a scenario of their own. Null keeps every earlier channel's
    // run untouched.
    static string CaptureAvatar(
        string scenarioName,
        float? buoyancy = null,
        float? modifier = null,
        float? slopeDeg = null)
    {
        NativeIdentity native = RequireAnchor();
        var capture = new AvatarCapture { SpeedModifier = modifier };
        Scenario source = Harness.Find(scenarioName);
        var scenario = new Scenario
        {
            Name = source.Name,
            Description = source.Description,
            Slopes = source.Slopes,
            UsesSlope = source.UsesSlope,
            DefaultDuration = source.DefaultDuration,
            DefaultHold = source.DefaultHold,
            World = source.World,
            Setup = run =>
            {
                source.Setup(run);
                if (buoyancy is float value)
                    run.Actor.Buoyancy = value;
                capture.Attach(scenarioName, run);
            },
            Input = run =>
            {
                source.Input(run);
                capture.BeforeHeartbeat();
            },
            Steady = source.Steady,
            SteadyFromPath = source.SteadyFromPath,
            Gap = source.Gap,
            PassedThrough = source.PassedThrough,
            UsesShot = source.UsesShot,
            AllowsTerrainFile = source.AllowsTerrainFile,
        };
        RunResult result = Harness.Run(
            scenario,
            new HarnessOptions
            {
                PhysicsRateHz = 0,
                AvatarSpeedModifier = modifier ?? 1f,
                SlopeDeg = slopeDeg,
            });
        ConfirmLoaded(native);
        capture.Finish(scenarioName, result);
        return capture.Text(scenarioName, result, native);
    }

    // Q148 (P3.14b): stairs, slopes and the loose-object gate — the row's four
    // closures. The row cites StepCharacter's stair block (4242-4264): the
    // step-up gate `!rec.LooseAtSide && !LooseObjectInStep(rec, ch, newVel, dt)`
    // (4246), the stick term (4249) and the `ExtendedUpdateSettings` the step
    // hands the controller (4250-4254).
    //
    // avatar-platform and avatar-platform-drop are the harness's own platform
    // scenarios (Harness.cs 1154-1169 with AddPlatform 792-797): a fixed
    // 4 x 4 x 0.5 m box whose top is 3 m above the level ground at (170, 60),
    // an avatar arriving standing on it for 10 s, and one arriving 3 m above
    // it (PlatformDrop 788), falling and landing. Both run the same
    // StepCharacter path with the platform as the ground — a prim, not the
    // terrain — under the row's stair and stick settings.
    //
    // avatar-stand-15 and avatar-stand-60 run the harness's avatar-stand
    // (Harness.cs 1145-1153: an avatar standing for 10 s at (128, 70) on the
    // slope course) at 15 and 60 degrees through `CaptureAvatar`'s slope
    // parameter. The descriptor's MaxSlopeAngle is 50 degrees (CharacterDesc.Default,
    // IPhysicsBackend.cs 346-360): 15 is inside it — `onWalkable` (4169), the
    // ground hold (4198) and no creep — and 60 is outside it: the ground state
    // is OnSteepGround, the hold does not fire, gravity resumes (4205) and
    // collide-and-slide sends the avatar down the face to the flat at its foot,
    // where the step's zeroed horizontal intent and the hold stop it. The state
    // lines carry the slide (`sliding 1`) and the stop.
    //
    // avatar-stairs is the oracle's own scenario — the harness has none: three
    // fixed boxes east of an avatar walking east at the walk request. Tread A's
    // top is 0.3 m above the ground, tread B's 0.6 m (a 0.3 m riser from A) and
    // the wall's 1.2 m (a 0.6 m riser from B). The first two risers are inside
    // the descriptor's StepHeight (0.45), so WalkStairsStepUp carries the
    // avatar over them; the wall's is over it, so no step-up happens and the
    // avatar is stopped at its west face for the rest of the run. "Step-up or
    // no-step is exact": the state lines carry the climb (z rising by each
    // riser, the ground body changing to the tread's, OnGround throughout) and
    // the stop (z flat, the asked velocity still the walk, the reported
    // velocity gone).
    //
    // avatar-loose-gate is not a scenario — the pinned backend driven directly,
    // like avatar-pushes and avatar-mass. The gate's second term is the pin's
    // own private `LooseObjectInStep` (3255-3281), reflected and called here:
    // the probe settles a character on a static ground box, then for each case
    // places a box and asks the pin's method its verdict at an explicit
    // velocity and dt. Every term of the gate is observable in a case: a
    // dynamic box in the feet path turns the gate off (the step-up goes to the
    // box instead — 4246's contract, and the comment at 4242-4245 names the
    // three-times-speed flip-over it prevents), and a static box in the same
    // place does not (the Dynamic filter); nor does a dynamic box beyond the
    // reach, beside the sweep, above it or below its lifted floor; nor a box on
    // the Dynamic layer with Static motion (the record's motion check); nor a
    // flying avatar, an avatar below the 0.01 m/s speed floor, or one that is
    // not on the ground. What the gate hands the step is the Rust side's own
    // wiring test through `read_character_extended_update`; the trajectory half
    // of "the avatar does not step up onto the loose object" — the contact
    // settings NoteCharacterBodyContact writes (3223-3253), the push and the
    // MoveOutOfCapsule (3283+, 3340+) — is the contact row's mechanism
    // (P3.14c, Q149), and docs/found/Q148.md records the boundary.
    static string AvatarPlatformText()
    {
        string first = CaptureAvatar("avatar-platform");
        string second = CaptureAvatar("avatar-platform");
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("avatar-platform recording differed between two reads");
        return first;
    }

    static string AvatarPlatformDropText()
    {
        string first = CaptureAvatar("avatar-platform-drop");
        string second = CaptureAvatar("avatar-platform-drop");
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("avatar-platform-drop recording differed between two reads");
        return first;
    }

    static string AvatarStandWalkableText()
    {
        string first = CaptureAvatar("avatar-stand", slopeDeg: 15f);
        string second = CaptureAvatar("avatar-stand", slopeDeg: 15f);
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("avatar-stand-15 recording differed between two reads");
        return first;
    }

    static string AvatarStandSteepText()
    {
        string first = CaptureAvatar("avatar-stand", slopeDeg: 60f);
        string second = CaptureAvatar("avatar-stand", slopeDeg: 60f);
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("avatar-stand-60 recording differed between two reads");
        return first;
    }

    static string AvatarStairsText()
    {
        string first = CaptureAvatarScenario(NewStairsScenario(), false);
        string second = CaptureAvatarScenario(NewStairsScenario(), false);
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("avatar-stairs recording differed between two reads");
        return first;
    }

    /// <summary>The oracle's own staircase, with a fresh geometry per run:
    /// three fixed boxes east of the avatar on the flat course, each resting on
    /// the course under it. Tread A's top is 0.3 m above the ground, tread B's
    /// 0.6 m (a 0.3 m riser from A) and the wall's 1.2 m (a 0.6 m riser from
    /// B) — over the descriptor's 0.45 m StepHeight, so the first two are
    /// stepped up and the wall is not. The local ids continue the harness's
    /// (actor 1000, other 1001, child 1002); the order the scene registers them
    /// in is the order the state lines' ground bodies name.</summary>
    static Scenario NewStairsScenario()
    {
        return new Scenario
        {
            Name = "avatar-stairs",
            Description = "An avatar walks east from level ground into two 0.3 m steps and a 0.6 m riser: it steps up the steps and is stopped by the riser.",
            DefaultDuration = _ => 6f,
            Setup = run =>
            {
                // The harness's own types: its scene calls take OpenMetaverse
                // vectors, as `avatar-walk`'s request does (Harness.cs 1181).
                float ground = run.GroundAt(172f, 60f);
                run.AddPart(PrimitiveBaseShape.CreateBox(), new Vector3(2f, 4f, 0.3f), new Vector3(172f, 60f, ground + 0.15f), Quaternion.Identity, false, StairsTreadALocal);
                run.AddPart(PrimitiveBaseShape.CreateBox(), new Vector3(2f, 4f, 0.6f), new Vector3(174f, 60f, ground + 0.3f), Quaternion.Identity, false, StairsTreadBLocal);
                run.AddPart(PrimitiveBaseShape.CreateBox(), new Vector3(2f, 4f, 1.2f), new Vector3(176f, 60f, ground + 0.6f), Quaternion.Identity, false, StairsWallLocal);
                run.AddAvatar(170f, 60f);
                run.Actor.TargetVelocity = new Vector3(AvatarForceScenarios.WalkRequest, 0f, 0f);
            },
        };
    }

    const uint StairsTreadALocal = 1003;
    const uint StairsTreadBLocal = 1004;
    const uint StairsWallLocal = 1005;

    static string AvatarLooseGateText()
    {
        string first = CaptureAvatarLooseGate();
        string second = CaptureAvatarLooseGate();
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("avatar-loose-gate recording differed between two reads");
        return first;
    }

    // The probe's dt: the recording's heartbeat rate, the rate the step these
    // verdicts gate runs at. The settle runs at the same dt.
    const float GateProbeDt = 1f / 11f;

    // The settle's steps: the character falls its centimetre of air onto the
    // ground box, and the second step finds it supported.
    const int GateProbeSettleSteps = 2;

    const uint GateProbeUserData = 4244u;

    static string CaptureAvatarLooseGate()
    {
        NativeIdentity native = RequireAnchor();
        var text = new StringBuilder();
        text.Append("format 1\n");
        text.Append("channel backend\n");
        text.Append("scenario avatar-loose-gate\n");
        text.Append("baseline ").Append(Baseline).Append('\n');
        text.Append("source JoltPhysicsBackend.cs 3255-3281\n");
        text.Append("source_gate JoltPhysicsBackend.cs 4246\n");
        text.Append("source_settings JoltPhysicsBackend.cs 4250-4254\n");
        text.Append("source_overlap JoltPhysicsBackend.cs 4776-4799\n");
        text.Append("source_unique JoltPhysicsBackend.cs 4894-4912\n");
        text.Append("native_file ").Append(native.File).Append('\n');
        text.Append("native_size ").Append(native.Bytes.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("native_sha256 ").Append(native.Sha256).Append('\n');
        text.Append("native_rid ").Append(native.Rid).Append('\n');
        text.Append("native_origin ").Append(native.Origin).Append('\n');
        text.Append("dt ").Append(F(GateProbeDt)).Append('\n');
        text.Append("settle_steps ").Append(GateProbeSettleSteps.ToString(CultureInfo.InvariantCulture)).Append('\n');
        // The ground: a 10 x 10 x 0.5 m static box, its top at z = 0, created
        // before the character so it takes the first body handle as the Rust
        // scene's ground box does.
        text.Append("ground_half ").Append(F(5f)).Append(' ').Append(F(5f)).Append(' ').Append(F(0.25f)).Append('\n');
        text.Append("ground_pos ").Append(F(0f)).Append(' ').Append(F(0f)).Append(' ').Append(F(-0.25f)).Append('\n');
        var settings = PhysicsBackendSettings.Default;
        var backend = new JoltPhysicsBackend();
        try
        {
            backend.Initialize(settings);
            ShapeId groundShape = backend.CreateBoxShape(new Num.Vector3(5f, 5f, 0.25f));
            BodyDesc groundDesc = BodyDesc.Default;
            groundDesc.Shape = groundShape;
            groundDesc.Position = new Num.Vector3(0f, 0f, -0.25f);
            groundDesc.MotionType = BodyMotionType.Static;
            groundDesc.Layer = PhysicsLayer.Static;
            groundDesc.Friction = 0.6f;
            groundDesc.Restitution = 0.5f;
            BodyId ground = backend.CreateBody(groundDesc);
            if (!ground.IsValid)
                throw new InvalidOperationException("the gate probe's ground box was refused");

            // The character as CharacterDesc.Default sits it: capsule 0.45/0.3,
            // 80 kg, 50 degrees, step 0.45, one centimetre of air over the
            // ground box's top.
            CharacterDesc desc = CharacterDesc.Default;
            desc.Position = new Num.Vector3(0f, 0f, 0.76f);
            desc.UserData = GateProbeUserData;
            AppendPushDesc(text, desc);
            CharacterId id = backend.CreateCharacter(desc);
            if (!id.IsValid)
                throw new InvalidOperationException("the gate probe's character was refused");
            object table = Member(backend, "_characters");
            MethodInfo tryGet = table.GetType().GetMethod("TryGet", Inst)
                ?? throw new InvalidOperationException("character TryGet is missing");
            object[] args = { id.Value, null };
            if (tryGet.Invoke(table, args) is not bool found || !found || args[1] == null)
                throw new InvalidOperationException("the gate probe's character record is missing");
            object rec = args[1];
            object controller = Member(rec, "Character")
                ?? throw new InvalidOperationException("the gate probe's controller is missing");
            MethodInfo gate = typeof(JoltPhysicsBackend)
                    .GetMethod("LooseObjectInStep", BindingFlags.Instance | BindingFlags.NonPublic)
                ?? throw new InvalidOperationException("LooseObjectInStep is missing");
            MethodInfo step = typeof(JoltPhysicsBackend)
                    .GetMethod("StepCharacter", BindingFlags.Instance | BindingFlags.NonPublic)
                ?? throw new InvalidOperationException("StepCharacter is missing");
            Num.Vector3 walk = new Num.Vector3(AvatarForceScenarios.WalkRequest, 0f, 0f);
            Num.Vector3 slow = new Num.Vector3(0.005f, 0f, 0f);
            Num.Vector3 caseHalf = new Num.Vector3(0.15f, 0.4f, 0.15f);
            Num.Vector3 inPath = new Num.Vector3(0.85f, 0f, 0.275f);

            // The in-air case first, before any step: the character as created
            // has touched nothing, so the ground-state term answers on its own.
            AppendGateCase(text, gate, rec, controller, backend, id, "in-air", caseHalf, inPath, true, true, walk, false);

            // The settle: two steps at the probe's dt with no intent, the
            // character falling its centimetre of air onto the ground box.
            for (int i = 0; i < GateProbeSettleSteps; i++)
                step.Invoke(backend, new object[] { rec, GateProbeDt });

            // The dynamic box in the feet path: the gate's one true answer, the
            // verdict that turns the step-up off. Its west face at x 0.7 is
            // past the reach a step without the +0.1 predictive distance would
            // sweep (0.372364 + 0.3 = 0.672364), so the case also pins the
            // reach.
            AppendGateCase(text, gate, rec, controller, backend, id, "dynamic-in-path", caseHalf, inPath, true, true, walk, false);
            // The same box static: the Dynamic filter answers, not the path.
            AppendGateCase(text, gate, rec, controller, backend, id, "static-in-path", caseHalf, inPath, false, false, walk, false);
            // Beyond the reach: the sweep ends at x 0.772364, the box starts at 1.5.
            AppendGateCase(text, gate, rec, controller, backend, id, "dynamic-far", caseHalf, new Num.Vector3(1.65f, 0f, 0.275f), true, true, walk, false);
            // Beside the sweep: the box's y span 0.45..1.25 is past the sweep's 0.3.
            AppendGateCase(text, gate, rec, controller, backend, id, "dynamic-lateral", caseHalf, new Num.Vector3(0.85f, 0.85f, 0.275f), true, true, walk, false);
            // Above the sweep: the box's z span 0.75..1.05 is past the sweep's top at 0.5.
            AppendGateCase(text, gate, rec, controller, backend, id, "dynamic-high", caseHalf, new Num.Vector3(0.85f, 0f, 0.9f), true, true, walk, false);
            // Below the sweep's lifted floor: the box's top at 0.04 is under the
            // sweep's bottom at feet + 0.05, the lift the +0.05 gives.
            AppendGateCase(text, gate, rec, controller, backend, id, "dynamic-low", new Num.Vector3(0.15f, 0.4f, 0.02f), new Num.Vector3(0.85f, 0f, 0.02f), true, true, walk, false);
            // The speed floor: at 0.005 m/s the reach is 0.100454 and the sweep
            // would end at 0.400454, over the box's west face at 0.35 — the
            // floor is what answers, not the reach.
            AppendGateCase(text, gate, rec, controller, backend, id, "slow", caseHalf, new Num.Vector3(0.5f, 0f, 0.275f), true, true, slow, false);
            // The Dynamic layer with Static motion: the query's filter passes the
            // box, the record's motion check is what answers. The Rust scene's
            // body of this kind is its kinematic physical prim, which jolt treats
            // as the pin's Static-motion box treats it here: neither moves, both
            // fail the record's motion check.
            AppendGateCase(text, gate, rec, controller, backend, id, "static-motion-dynamic-layer", caseHalf, inPath, false, true, walk, false);
            // Flying last: the flag goes through the pin's own
            // SetCharacterMovement, and nothing after it needs the character
            // grounded.
            AppendGateCase(text, gate, rec, controller, backend, id, "flying", caseHalf, inPath, true, true, walk, true);
        }
        finally
        {
            backend.Dispose();
        }
        ConfirmLoaded(native);
        return text.ToString().Replace("\r\n", "\n");
    }

    /// <summary>One gate case: the box placed, the pin's own
    /// `LooseObjectInStep` asked at the case's velocity, and the verdict with
    /// the character state the gate read and the box parameters it weighed,
    /// every float as its bits. The box leaves before the next case, as the
    /// probe's Rust half removes it.</summary>
    static void AppendGateCase(
        StringBuilder text,
        MethodInfo gate,
        object rec,
        object controller,
        JoltPhysicsBackend backend,
        CharacterId id,
        string name,
        Num.Vector3 boxHalf,
        Num.Vector3 boxPos,
        bool dynamicMotion,
        bool dynamicLayer,
        Num.Vector3 velocity,
        bool flying)
    {
        ShapeId boxShape = backend.CreateBoxShape(boxHalf);
        BodyDesc boxDesc = BodyDesc.Default;
        boxDesc.Shape = boxShape;
        boxDesc.Position = boxPos;
        boxDesc.MotionType = dynamicMotion ? BodyMotionType.Dynamic : BodyMotionType.Static;
        boxDesc.Layer = dynamicLayer ? PhysicsLayer.Dynamic : PhysicsLayer.Static;
        boxDesc.Friction = 0.6f;
        boxDesc.Restitution = 0.5f;
        if (dynamicMotion)
        {
            boxDesc.LinearDamping = 0.02f;
            boxDesc.AngularDamping = 0.05f;
            boxDesc.GravityFactor = 1f;
            boxDesc.Mass = 0f;
            boxDesc.Density = 10f;
            boxDesc.Ccd = ContinuousCollision.WhenFast;
            boxDesc.StartActive = false;
        }
        BodyId box = backend.CreateBody(boxDesc);
        if (!box.IsValid)
            throw new InvalidOperationException(name + " gate box was refused");
        if (flying)
            backend.SetCharacterMovement(id, Num.Vector3.Zero, false, true);
        bool verdict = (bool)gate.Invoke(backend, new object[] { rec, controller, velocity, GateProbeDt });
        Num.Vector3 charPos = (Num.Vector3)Member(controller, "Position");
        object groundState = Member(controller, "GroundState");
        uint groundBody = (uint)Member(controller, "GroundBodyId");
        bool supported = (bool)Member(controller, "IsSupported");
        bool recFlying = (bool)Member(rec, "Flying");
        text.Append("case ").Append(name).Append('\n');
        text.Append("  velocity ").Append(F(velocity.X)).Append(' ').Append(F(velocity.Y)).Append(' ').Append(F(velocity.Z)).Append('\n');
        text.Append("  dt ").Append(F(GateProbeDt)).Append('\n');
        text.Append("  flying ").Append(AvatarCapture.Bit(recFlying)).Append('\n');
        text.Append("  box_half ").Append(F(boxHalf.X)).Append(' ').Append(F(boxHalf.Y)).Append(' ').Append(F(boxHalf.Z)).Append('\n');
        text.Append("  box_pos ").Append(F(boxPos.X)).Append(' ').Append(F(boxPos.Y)).Append(' ').Append(F(boxPos.Z)).Append('\n');
        text.Append("  box_motion ").Append(dynamicMotion ? "dynamic" : "static").Append('\n');
        text.Append("  box_layer ").Append(dynamicLayer ? "dynamic" : "static").Append('\n');
        text.Append("  verdict ").Append(AvatarCapture.Bit(verdict)).Append('\n');
        text.Append("  char_pos ").Append(F(charPos.X)).Append(' ').Append(F(charPos.Y)).Append(' ').Append(F(charPos.Z)).Append('\n');
        text.Append("  char_gstate ").Append(groundState).Append('\n');
        text.Append("  char_ground ").Append(groundBody.ToString("X8", CultureInfo.InvariantCulture)).Append('\n');
        text.Append("  char_supported ").Append(AvatarCapture.Bit(supported)).Append('\n');
        backend.RemoveBody(box);
    }

    /// <summary>The run's avatar: its backend, its handle and the state lines.</summary>
    sealed class AvatarCapture
    {
        internal IPhysicsBackend Backend;
        internal uint CharHandle;
        internal uint MarkerHandle;
        internal readonly List<string> States = new();
        internal int Captured;

        /// <summary>True when each state line carries the module's latch bit
        /// (`latched`), read from the actor's `_jumpLatched` after the
        /// heartbeat's Input and before its step: the airborne-jump recording
        /// (Q147) carries it, the rest do not, so only that fixture moves.</summary>
        internal bool LatchBits;

        /// <summary>The run's avatar actor, the latch bit's owner.</summary>
        internal object Actor;

        /// <summary>Q195 (P3.75): attach to the run's second actor instead of
        /// its first. The shuttle scenario makes the deck the actor and the
        /// avatar the second actor (ShuttleScenarios.Ride's Setup), so its
        /// capture attaches here to `run.Other`.</summary>
        internal bool AttachOther;

        /// <summary>The descriptor and intent block, read while the run is alive.</summary>
        internal string CharacterBlock;

        /// <summary>The speed modifier this run asked under (Q574), written
        /// into the header only where the caller named one: the harness's own
        /// default is 1f, so the channels recorded before this row carry no
        /// line and the Rust replay reads 1.0 for them.</summary>
        internal float? SpeedModifier;

        /// <summary>Set once the avatar's record has been attached.</summary>
        internal bool Attached;

        /// <summary>The heartbeats whose Input ran before this call; at attach
        /// it is the count of the run's heartbeats before the avatar arrived.</summary>
        internal int Calls;

        /// <summary>The heartbeats that ran before the avatar arrived: the run's
        /// samples from there on are the avatar's, and its states are captured
        /// from there on. Zero for a scenario whose avatar exists at Setup.</summary>
        internal int Arrival;

        /// <summary>Q146: the heartbeats completed when the fly-off Input ran
        /// — the beat a replay flips its own intent before, the same way
        /// `arrival` is the beat a replay adds an avatar at. Null in every
        /// channel but the fly-returning-to-walk one.</summary>
        internal int? WalkAt;

        /// <summary>A scenario whose avatar arrives mid-run waits here for the
        /// heartbeat that adds it, then attaches.</summary>
        internal (string Name, Run Run)? Pending;

        internal void Attach(string scenarioName, Run run)
        {
            if (run.PhysicsScene is not JoltScene scene)
                throw new InvalidOperationException(scenarioName + " scene was not Jolt");
            // Q195 (P3.75): the shuttle's avatar is the run's second actor,
            // its deck the first, so the target is a field and not the actor.
            object target = AttachOther ? run.Other : run.Actor;
            if (target is null)
                throw new InvalidOperationException(
                    scenarioName + (AttachOther ? " run has no rider" : " run has no actor"));
            Actor = target;
            Backend = Member(scene, "_backend") as IPhysicsBackend
                ?? throw new InvalidOperationException(scenarioName + " backend is missing");
            if (!HasCharacter(target))
            {
                // avatar-stand-up-inside adds its avatar mid-run, at 1 s, as
                // ScenePresence.StandUp places one with no clearance check;
                // the attach retries on a later heartbeat.
                Pending = (scenarioName, run);
                return;
            }
            object character = Member(target, "_character");
            object value = Member(character, "Value");
            if (value is not uint handle)
                throw new InvalidOperationException(scenarioName + " character handle is not a uint");
            CharHandle = handle;
            object record = CharacterRecord();
            object markerRecord = Member(record, "MarkerRecord")
                ?? throw new InvalidOperationException(scenarioName + " character has no query marker");
            object markerHandle = Member(markerRecord, "Handle");
            if (markerHandle is not uint marker)
                throw new InvalidOperationException(scenarioName + " marker handle is not a uint");
            MarkerHandle = marker;
            if (!Backend.TryGetBodyState(new BodyId(MarkerHandle), out _))
                throw new InvalidOperationException(scenarioName + " marker body state is missing");
            // The backend tears the character records down when the run ends, so
            // everything the text reads from the record is taken here.
            CharacterBlock = CharacterText(record, markerRecord);
            Arrival = Calls;
            Attached = true;
        }

        /// <summary>True when the actor's runtime type carries a non-null
        /// `_character` member: the avatar actors (JoltCharacter) do, a prim
        /// part's actor (JoltPrim) does not.</summary>
        internal static bool HasCharacter(object actor)
        {
            const BindingFlags flags = BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic;
            Type type = actor.GetType();
            PropertyInfo property = type.GetProperty("_character", flags);
            if (property != null)
                return property.GetValue(actor) != null;
            FieldInfo field = type.GetField("_character", flags);
            return field != null && field.GetValue(actor) != null;
        }

        // The harness calls Input before every heartbeat, so the capture taken here is the state the coming
        // step will read: state 0 is the state at creation, state k the state after heartbeat k-1. A scenario
        // whose avatar arrives mid-run attaches on the heartbeat that adds it and captures from there.
        internal void BeforeHeartbeat()
        {
            if (!Attached && Pending is (var name, var run))
                Attach(name, run);
            if (Attached)
                Capture();
            Calls++;
        }

        private object CharacterRecord()
        {
            object table = Member(Backend!, "_characters");
            MethodInfo tryGet = table.GetType().GetMethod("TryGet", Inst)
                ?? throw new InvalidOperationException("character TryGet is missing");
            object[] args = { CharHandle, null };
            if (tryGet.Invoke(table, args) is not bool found || !found || args[1] == null)
                throw new InvalidOperationException("character record is missing");
            return args[1];
        }

        private void Capture()
        {
            IPhysicsBackend backend = Backend
                ?? throw new InvalidOperationException("avatar backend was never attached");
            if (!backend.TryGetCharacterState(new CharacterId(CharHandle), out CharacterState state))
                throw new InvalidOperationException("character state is missing");
            object record = CharacterRecord();
            Num.Vector3 asked = (Num.Vector3)Member(record, "StepVelocity");
            bool placed = (bool)Member(record, "Placed");
            uint markerBodyId = (uint)Member(record, "MarkerBodyId");
            object controller = Member(record, "Character")
                ?? throw new InvalidOperationException("character controller is missing");
            object groundState = Member(controller, "GroundState");
            if (!backend.TryGetBodyState(new BodyId(MarkerHandle), out BodyState marker))
                throw new InvalidOperationException("marker body state is missing");
            int active = backend.GetCapacityStats().ActiveBodyCount;
            var words = new List<string>
            {
                "state", Captured.ToString(CultureInfo.InvariantCulture),
                "px", F(state.Position.X), "py", F(state.Position.Y), "pz", F(state.Position.Z),
                "vx", F(state.LinearVelocity.X), "vy", F(state.LinearVelocity.Y), "vz", F(state.LinearVelocity.Z),
                "ax", F(asked.X), "ay", F(asked.Y), "az", F(asked.Z),
                "ground", state.GroundBody.IsValid ? state.GroundBody.Value.ToString(CultureInfo.InvariantCulture) : "none",
                "terrain", Bit(state.GroundIsTerrain),
                "supported", Bit(state.IsSupported),
                "sliding", Bit(state.IsSliding),
                "nx", F(state.GroundNormal.X), "ny", F(state.GroundNormal.Y), "nz", F(state.GroundNormal.Z),
                "gstate", groundState.ToString(),
                "marker", F(marker.Position.X), F(marker.Position.Y), F(marker.Position.Z),
                "marker_body", markerBodyId.ToString("X8"),
                "active", active.ToString(CultureInfo.InvariantCulture),
                "placed", Bit(placed),
            };
            if (LatchBits)
            {
                // The module's latch as this heartbeat's Input left it: the
                // press latched it (`AvatarJump`, JoltCharacter.cs 370-376)
                // and the drain of the step it is about to run releases it
                // when the avatar has left the ground or is unsupported
                // (205-210).
                words.Add("latched");
                words.Add(Bit((bool)Member(Actor!, "_jumpLatched")));
            }
            States.Add(string.Join(' ', words));
            Captured++;
        }

        internal void Finish(string scenarioName, RunResult result)
        {
            int frames = result.Samples.Count;
            int avatarFrames = frames - Arrival;
            if (States.Count != avatarFrames)
                throw new InvalidOperationException(
                    scenarioName + " captured " + States.Count.ToString(CultureInfo.InvariantCulture)
                    + " states for " + avatarFrames.ToString(CultureInfo.InvariantCulture) + " frames");
            if (frames < 2)
                throw new InvalidOperationException(scenarioName + " produced too few samples");
        }

        internal string Text(string scenarioName, RunResult result, NativeIdentity native)
        {
            float slope = (float)result.SlopeDeg;
            var text = new StringBuilder();
            text.Append(FormatLine).Append('\n');
            text.Append("channel harness\n");
            text.Append("scenario ").Append(scenarioName).Append('\n');
            // The knob the run asked under, as float bits (Q574). The scenario
            // is the harness's own; this line is what this run differed by.
            if (SpeedModifier is float modifier)
                text.Append("speed_modifier ").Append(F(modifier)).Append('\n');
            text.Append("slope ").Append(F(slope)).Append('\n');
            text.Append("rate_hz ").Append(result.RateHz.ToString("R", CultureInfo.InvariantCulture)).Append('\n');
            text.Append("physics_rate_hz ").Append(result.PhysicsRateHz.ToString("R", CultureInfo.InvariantCulture)).Append('\n');
            // The span the stored state and sample lines cover — the
            // avatar's own heartbeats, not the scenario's whole run when it
            // arrives mid-run. `frames` equals duration * rate_hz exactly,
            // and the Rust replay asserts that.
            text.Append("duration ").Append((States.Count / result.RateHz)
                .ToString("R", CultureInfo.InvariantCulture)).Append('\n');
            text.Append("frames ").Append(States.Count.ToString(CultureInfo.InvariantCulture)).Append('\n');
            if (Arrival > 0)
                text.Append("arrival ").Append(Arrival.ToString(CultureInfo.InvariantCulture)).Append('\n');
            // Q146: the fly-returning-to-walk channel's flip beat; null in
            // every other channel, and the line is written by none of them.
            if (WalkAt is int walkAt)
                text.Append("walk_at ").Append(walkAt.ToString(CultureInfo.InvariantCulture)).Append('\n');
            text.Append("reads 2\n");
            // The pin's own steady-speed measurement (Harness.Summarise
            // 2149-2154): a scenario that sets SteadyFromPath takes the path
            // measure (walk, run and fly: Harness.WalkSpeed 863-879, the
            // horizontal distance from the first sample at or after 1 s to the
            // last over the time between them), and any other takes the mean of
            // the samples its Steady predicate accepts. NaN when neither
            // matched. Q145 measures the same samples the same way on the Rust
            // side and compares both numbers.
            text.Append("steady ").Append(F(result.Summary.SteadySpeed)).Append('\n');
            text.Append("steady_horizontal ").Append(F(result.Summary.SteadyHorizontalSpeed)).Append('\n');
            // The release measurement, for the one scenario that sets a release
            // (`avatar-jump`, Q147): the harness's own `Summary.ReleaseT` and
            // `Summary.PeakRise` (Harness.cs 2122-2133 — `relZ` is the last
            // sample at or after the release's Z, and PeakRise the highest the
            // samples after the release reach above it). The Rust replay
            // derives the release sample's own Z from its bit-matched samples
            // by the same rule, measures its own peak rise the same way, and
            // compares both against these lines.
            if (!double.IsNaN(result.Summary.ReleaseT))
            {
                text.Append("release_t ").Append(result.Summary.ReleaseT.ToString("R", CultureInfo.InvariantCulture)).Append('\n');
                text.Append("peak_rise ").Append(F(result.Summary.PeakRise)).Append('\n');
            }
            text.Append("baseline ").Append(Baseline).Append('\n');
            text.Append("heartbeat 1/11\n");
            text.Append("native_file ").Append(native.File).Append('\n');
            text.Append("native_size ").Append(native.Bytes.ToString(CultureInfo.InvariantCulture)).Append('\n');
            text.Append("native_sha256 ").Append(native.Sha256).Append('\n');
            text.Append("native_rid ").Append(native.Rid).Append('\n');
            text.Append("native_origin ").Append(native.Origin).Append('\n');
            text.Append("package ").Append(JoltNative.PackageId).Append('\n');
            text.Append("package_version ").Append(JoltNative.PackageVersion).Append('\n');
            AppendTerrain(text, slope);
            text.Append(CharacterBlock);
            foreach (string line in States)
                text.Append(line).Append('\n');
            // The samples before the avatar arrived are the scenario's first
            // actor's (a mid-run arrival); the recording carries the avatar's.
            for (int at = Arrival; at < result.Samples.Count; at++)
            {
                Sample sample = result.Samples[at];
                text.Append("sample ")
                    .Append(F(sample.Position.X)).Append(' ').Append(F(sample.Position.Y)).Append(' ').Append(F(sample.Position.Z))
                    .Append(' ').Append(F(sample.Velocity.X)).Append(' ').Append(F(sample.Velocity.Y)).Append(' ').Append(F(sample.Velocity.Z))
                    .Append(" touching ").Append(sample.Touching ? "1" : "0")
                    .Append(" active ").Append(sample.Active.ToString(CultureInfo.InvariantCulture))
                    .Append('\n');
            }
            return text.ToString();
        }

        // The descriptor and intent block, taken in Attach while the record is
        // alive. The creation position is the first state line's px py pz.
        private string CharacterText(object record, object markerRecord)
        {
            var text = new StringBuilder();
            text.Append("desc_half_height ").Append(F((float)Member(record, "CapsuleHalfHeight"))).Append('\n');
            text.Append("desc_radius ").Append(F((float)Member(record, "CapsuleRadius"))).Append('\n');
            text.Append("desc_support_radius ").Append(F((float)Member(record, "SupportRadius"))).Append('\n');
            text.Append("desc_mass ").Append(F((float)Member(record, "Mass"))).Append('\n');
            text.Append("desc_max_slope ").Append(F((float)Member(record, "MaxSlopeAngle"))).Append('\n');
            text.Append("desc_step_height ").Append(F((float)Member(record, "StepHeight"))).Append('\n');
            text.Append("desc_push_strength ").Append(F((float)Member(record, "PushStrength"))).Append('\n');
            text.Append("desc_jump_speed ").Append(F((float)Member(record, "JumpSpeed"))).Append('\n');
            text.Append("desc_user_data ").Append(((uint)Member(record, "UserData")).ToString(CultureInfo.InvariantCulture)).Append('\n');
            text.Append("desc_wants_contact_events ").Append(Bit((bool)Member(record, "WantsContactEvents"))).Append('\n');
            // The attachment's buoyancy the record holds (5567). The gravity
            // scale `Gravity.Z * (1f - rec.Buoyancy)` (4118) reads it, and
            // `SetCharacterBuoyancy` (4428-4434) is its writer; the scenarios
            // that set none hold zero.
            text.Append("desc_buoyancy ").Append(F((float)Member(record, "Buoyancy"))).Append('\n');
            Num.Vector3 desired = (Num.Vector3)Member(record, "DesiredVelocity");
            text.Append("intent_desired ")
                .Append(F(desired.X)).Append(' ').Append(F(desired.Y)).Append(' ').Append(F(desired.Z)).Append('\n');
            text.Append("intent_jump ").Append(Bit((bool)Member(record, "JumpRequested"))).Append('\n');
            text.Append("intent_flying ").Append(Bit((bool)Member(record, "Flying"))).Append('\n');
            Num.Vector3 carry = (Num.Vector3)Member(record, "Carry");
            text.Append("carry ").Append(F(carry.X)).Append(' ').Append(F(carry.Y)).Append(' ').Append(F(carry.Z)).Append('\n');
            Num.Vector3 push = (Num.Vector3)Member(record, "Push");
            text.Append("push ").Append(F(push.X)).Append(' ').Append(F(push.Y)).Append(' ').Append(F(push.Z)).Append('\n');
            text.Append("character_handle ").Append(CharHandle.ToString(CultureInfo.InvariantCulture)).Append('\n');
            text.Append("marker_handle ").Append(MarkerHandle.ToString(CultureInfo.InvariantCulture)).Append('\n');
            text.Append("marker_layer ").Append(Member(markerRecord, "Layer").ToString()).Append('\n');
            text.Append("marker_motion ").Append(Member(markerRecord, "MotionType").ToString()).Append('\n');
            text.Append("marker_user_data ").Append(((uint)Member(markerRecord, "UserData")).ToString(CultureInfo.InvariantCulture)).Append('\n');
            text.Append("marker_wants_contact_events ").Append(Bit((bool)Member(markerRecord, "WantsContactEvents"))).Append('\n');
            // What CreateCharacter and the first StepCharacter leave to the
            // platform's arithmetic, sourced from the pin itself so a wrong
            // constant on the port's side cannot hide behind a formula both
            // sides share: the up axis and the supporting plane's normal are
            // the library constant the pin's settings initializer writes
            // (`Up = Vector3.UnitZ`, `new Plane(Vector3.UnitZ, ...)`,
            // 3176-3177); the plane's distance is the pin's own
            // `SupportRadiusOf` (3170) invoked through reflection, negated
            // as the pin negates it (3177); the push strength's scale is the
            // pin's own `PushStrengthBaseNewtons` (714) reflected, under the
            // pin's `MathF.Max(0f, ...)` (3180); the capsule's Y-to-Z turn
            // is the pin's own `CapsuleYToZ` (710) field read. The backend
            // keeps no live settings object to read — it builds them locally
            // at 3043 and 3920 and hands them to the controller — so these
            // are the pin's own construction inputs; the edge-removal flag
            // and the push knobs are live reads of the backend's settings.
            // The ExtendedUpdateSettings have no live source either — the
            // pin builds them inside StepCharacter each step and keeps none
            // (4246-4253) — so their two overwritten fields mirror those
            // lines and the rest are the library's constructor defaults. The
            // step-up is on: nothing loose is in the way, `LooseAtSide` has no
            // writer and `LooseObjectInStep` — wired into the step by Q148 —
            // finds no dynamic body in a scene with none, every channel here
            // included; the gate's own verdicts are the loose-gate probe's
            // below. The stick-to-floor sweep takes the pin's own condition
            // at 4249, `!hovering && (rec.Flying || gz < 0f)`, with `gz` the
            // pin's buoyancy scale at 4118 and no hover set in any scenario
            // here. Buoyancy 1 scales gravity to zero, `gz < 0f` is false, and
            // the pin hands the controller no sweep at all — which is what
            // holds the avatar level as it walks off the ledge, where sticking
            // would draw it down round the corner (4247-4248).
            object backendSettings = Member(Backend!, "_settings");
            float stepHeight = (float)Member(record, "StepHeight");
            float buoyancy = (float)Member(record, "Buoyancy");
            Num.Vector3 gravity = (Num.Vector3)Member(backendSettings, "Gravity");
            bool stick = (bool)Member(record, "Flying") || gravity.Z * (1f - buoyancy) < 0f;
            var ext = new JoltPhysicsSharp.ExtendedUpdateSettings
            {
                WalkStairsStepUp = new Num.Vector3(0f, 0f, MathF.Max(0f, stepHeight)),
                StickToFloorStepDown = stick
                    ? new Num.Vector3(0f, 0f, -MathF.Max(0.05f, stepHeight))
                    : Num.Vector3.Zero,
            };
            const BindingFlags pinned = BindingFlags.Static | BindingFlags.Public | BindingFlags.NonPublic;
            Type backendType = typeof(JoltPhysicsBackend);
            float baseNewtons = (float)backendType.GetField("PushStrengthBaseNewtons", pinned)!.GetValue(null)!;
            float supportRadius = (float)backendType
                .GetMethod("SupportRadiusOf", pinned)!
                .Invoke(null, new object[] { (float)Member(record, "CapsuleRadius") })!;
            Num.Quaternion turn = (Num.Quaternion)backendType.GetField("CapsuleYToZ", pinned)!.GetValue(null)!;
            Num.Vector3 up = Num.Vector3.UnitZ;
            text.Append("settings_up ").Append(F(up.X)).Append(' ').Append(F(up.Y)).Append(' ').Append(F(up.Z)).Append('\n');
            text.Append("settings_plane_normal ").Append(F(up.X)).Append(' ').Append(F(up.Y)).Append(' ').Append(F(up.Z)).Append('\n');
            text.Append("settings_plane_distance ").Append(F(-supportRadius)).Append('\n');
            text.Append("settings_edge_removal ")
                .Append(Bit((bool)Member(backendSettings, "AvatarInternalEdgeRemoval"))).Append('\n');
            text.Append("settings_max_strength ")
                .Append(F(MathF.Max(0f, (float)Member(record, "PushStrength")) * baseNewtons)).Append('\n');
            text.Append("push_cap ").Append(F((float)Member(backendSettings, "AvatarPushMaxSpeed"))).Append('\n');
            text.Append("push_recovery ").Append(F((float)Member(backendSettings, "AvatarPushRecovery"))).Append('\n');
            text.Append("ext_step_up ").Append(F(ext.WalkStairsStepUp.X)).Append(' ')
                .Append(F(ext.WalkStairsStepUp.Y)).Append(' ').Append(F(ext.WalkStairsStepUp.Z)).Append('\n');
            text.Append("ext_step_down ").Append(F(ext.StickToFloorStepDown.X)).Append(' ')
                .Append(F(ext.StickToFloorStepDown.Y)).Append(' ').Append(F(ext.StickToFloorStepDown.Z)).Append('\n');
            text.Append("ext_min_step_forward ").Append(F(ext.WalkStairsMinStepForward)).Append('\n');
            text.Append("ext_step_forward_test ").Append(F(ext.WalkStairsStepForwardTest)).Append('\n');
            text.Append("ext_cos_angle ").Append(F(ext.WalkStairsCosAngleForwardContact)).Append('\n');
            text.Append("ext_step_down_extra ").Append(F(ext.WalkStairsStepDownExtra.X)).Append(' ')
                .Append(F(ext.WalkStairsStepDownExtra.Y)).Append(' ').Append(F(ext.WalkStairsStepDownExtra.Z)).Append('\n');
            text.Append("capsule_rotation ").Append(F(turn.X)).Append(' ').Append(F(turn.Y)).Append(' ')
                .Append(F(turn.Z)).Append(' ').Append(F(turn.W)).Append('\n');
            return text.ToString();
        }

        internal static string Bit(bool value) => value ? "1" : "0";
    }

    static void AppendTerrain(StringBuilder text, float slope)
    {
        // Course.Heightmap: rows constant in x, z = HeightAt(y, slope).
        var map = new float[Course.Size * Course.Size];
        for (int y = 0; y < Course.Size; y++)
        {
            float z = Course.HeightAt(y, slope);
            for (int x = 0; x < Course.Size; x++)
                map[y * Course.Size + x] = z;
        }
        text.Append("terrain course 256\n");
        text.Append("terrain_formula z = y <= 40 ? 25 : 25 + (min(y, 100) - 40) * tan(slope * PI / 180)\n");
        text.Append("terrain_rows ").Append(Course.Size.ToString(CultureInfo.InvariantCulture)).Append('\n');
        for (int y = 0; y < Course.Size; y++)
            text.Append("row ").Append(y.ToString(CultureInfo.InvariantCulture)).Append(' ')
                .Append(F(Course.HeightAt(y, slope))).Append('\n');
        text.Append("terrain_sha256 ").Append(FloatMapSha256(map)).Append('\n');
    }

    static string FloatMapSha256(float[] map)
    {
        var bytes = new byte[map.Length * sizeof(float)];
        for (int i = 0; i < map.Length; i++)
        {
            byte[] le = BitConverter.GetBytes(map[i]);
            if (!BitConverter.IsLittleEndian)
                Array.Reverse(le);
            Buffer.BlockCopy(le, 0, bytes, i * sizeof(float), sizeof(float));
        }
        return Convert.ToHexString(SHA256.HashData(bytes));
    }

    // Q195 (P3.75): the shuttle channels — a rider on a deck that keyframed
    // motion moves. The run is the harness's own shuttle scenario
    // (ShuttleScenarios.Ride), keyframed: the deck is a non-physical prim moved
    // along a speed profile by a position set every 50 ms with
    // PhysicsActor.MovedByKeyframedMotion on, as core plays llSetKeyframedMotion
    // (JoltPrim.Kinematic.cs 9-31). It runs at physics rate 0 — one step per
    // 1/11 s heartbeat — under the VehicleBehaviour key the rig's runs set
    // (KinematicTestRig.Run), the shipped default (JoltConfig.cs 66), and
    // ShippedConfig's own keys, as the rig's do.
    //
    // The deck is the run's actor and the avatar its second actor (Ride's
    // Setup), so a sample's Position is the deck and Other the avatar — the
    // reverse of the avatar-platform channels. The capture attaches to the
    // second actor (AvatarCapture.AttachOther). Three series are read per
    // heartbeat, each where the harness reads:
    //   - the state line, the avatar's, in the avatar-platform format: state 0
    //     at creation, state k after heartbeat k-1;
    //   - the body line, the deck's body: the handle its actor holds (the
    //     backend's table handle — CreateBody returns `new BodyId(handle)`,
    //     JoltPhysicsBackend.cs 2169, the space the state line's ground field
    //     and the Rust side's body read answer in), its position, its linear
    //     velocity and its awake bit. The handle steps a generation when the
    //     hint recreates the body (on, and off again at EndHint), the pose
    //     trails the object's set pose by the follow band while the body is
    //     tracked, and the velocity is what the move gave it: together the
    //     three are the support mechanism's own trace. The deck's object pose —
    //     the prim's `_position` cache, the last set — is in the sample line.
    //     Its velocity cache is not: a kinematic prim's drain skips
    //     (JoltPrim.cs 681-682), so the cache holds the zero it was born with
    //     and says nothing the body line does not; the deck's IsColliding is
    //     not carried either — it is BodyHadContact (2975-2985), the contact
    //     listener's per-step bookkeeping, which belongs to the contact row
    //     (P3.14c) and not to this one.
    //   - the sample line, both objects: the deck's object pose, the avatar's
    //     object pose and reported velocity, and the engine's awake count.
    //
    // After the run the pin's own figures (ShuttleScenarios.Measure 296-340)
    // are recorded as double hex bits: the row's closure (RiderOnMovingDeckTests.cs
    // 63-66 — on at the end, the deck's stop time known, the rider's speed
    // against the stopped deck under 0.3 m/s, no lost contact) is asserted on
    // the Rust side against them and against the Rust replay's own measure of
    // the same samples.
    //
    // Two channels: `shuttle-keyframed-0`, the rider standing at the deck's
    // middle — support retained throughout; and `shuttle-keyframed-2.5-drop2.6`,
    // the rider 2.5 m ahead of the middle and 2.6 m above the deck — it falls
    // and lands on the moving deck, support lost and then retained. The
    // physical-sled, linkset and region-crossing variants of the scenario are
    // other rows' (the sled is the vehicle row, P3.20b+; the crossing is the
    // scene-level border mechanics), and the keyframed variant is what this
    // row's hint port moves. Two reads of each must agree byte for byte.
    static string AvatarShuttleStandText()
    {
        string first = CaptureShuttle(0f, 0f);
        string second = CaptureShuttle(0f, 0f);
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("shuttle-keyframed-0 recording differed between two reads");
        return first;
    }

    static string AvatarShuttleDropText()
    {
        string first = CaptureShuttle(2.5f, 2.6f);
        string second = CaptureShuttle(2.5f, 2.6f);
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("shuttle-keyframed-2.5-drop2.6 recording differed between two reads");
        return first;
    }

    static string CaptureShuttle(float ahead, float drop)
    {
        NativeIdentity native = RequireAnchor();
        var capture = new ShuttleCapture { Ahead = ahead, Drop = drop };
        Scenario source = ShuttleScenarios.Ride(false, ahead, drop: drop);
        var scenario = new Scenario
        {
            Name = source.Name,
            Description = source.Description,
            Slopes = source.Slopes,
            UsesSlope = source.UsesSlope,
            DefaultDuration = source.DefaultDuration,
            DefaultHold = source.DefaultHold,
            World = source.World,
            Setup = run =>
            {
                source.Setup(run);
                capture.Attach(source.Name, run);
            },
            Input = run =>
            {
                source.Input(run);
                capture.BeforeHeartbeat();
            },
            Steady = source.Steady,
            SteadyFromPath = source.SteadyFromPath,
            Gap = source.Gap,
            PassedThrough = source.PassedThrough,
            UsesShot = source.UsesShot,
            AllowsTerrainFile = source.AllowsTerrainFile,
        };
        var options = new HarnessOptions { RateHz = 11.0, PhysicsRateHz = 0 };
        options.Jolt["VehicleBehaviour"] = "InWorldz";
        RunResult result = Harness.Run(scenario, options);
        ConfirmLoaded(native);
        capture.Finish(source.Name, result);
        return capture.Text(source.Name, result, native);
    }

    static string F64(double value) =>
        BitConverter.DoubleToInt64Bits(value).ToString("X16", CultureInfo.InvariantCulture);

    /// <summary>The shuttle run's capture: the avatar's own lines through an
    /// inner AvatarCapture attached to the run's second actor, the deck body's
    /// line per heartbeat, and the pin's figures after the run.</summary>
    sealed class ShuttleCapture
    {
        internal readonly AvatarCapture Avatar = new();
        internal float Ahead;
        internal float Drop;
        internal Run Run;
        internal readonly List<string> Bodies = new();
        internal ShuttleScenarios.Figures Figures;

        internal void Attach(string scenarioName, Run run)
        {
            if (run.Other is null)
                throw new InvalidOperationException(scenarioName + " run has no rider");
            Avatar.AttachOther = true;
            Avatar.Attach(scenarioName, run);
            Run = run;
        }

        // The harness calls Input before every heartbeat, so this reads what the
        // coming step sees: the state line is the avatar's and the body line the
        // deck's, after the hint toggle and the pose sets this heartbeat's Input
        // made (a toggle recreates the body inside the Input, so the handle the
        // line carries is the new one and the pose the old body's).
        internal void BeforeHeartbeat()
        {
            Avatar.BeforeHeartbeat();
            CaptureBody();
        }

        private void CaptureBody()
        {
            IPhysicsBackend backend = Avatar.Backend
                ?? throw new InvalidOperationException("shuttle backend was never attached");
            BodyId deck = (BodyId)Member(Run.Actor, "_body");
            if (!backend.TryGetBodyState(deck, out BodyState state))
                throw new InvalidOperationException("deck body state is missing");
            var words = new List<string>
            {
                "body", Bodies.Count.ToString(CultureInfo.InvariantCulture),
                "handle", deck.Value.ToString(CultureInfo.InvariantCulture),
                "px", F(state.Position.X), "py", F(state.Position.Y), "pz", F(state.Position.Z),
                "vx", F(state.LinearVelocity.X), "vy", F(state.LinearVelocity.Y), "vz", F(state.LinearVelocity.Z),
                "active", (state.Flags & BodyStateFlags.Active) != 0 ? "1" : "0",
            };
            Bodies.Add(string.Join(' ', words));
        }

        internal void Finish(string scenarioName, RunResult result)
        {
            Avatar.Finish(scenarioName, result);
            int frames = result.Samples.Count;
            if (Bodies.Count != Avatar.States.Count)
                throw new InvalidOperationException(
                    scenarioName + " captured " + Bodies.Count.ToString(CultureInfo.InvariantCulture)
                    + " body lines for " + Avatar.States.Count.ToString(CultureInfo.InvariantCulture) + " states");
            if (frames != Avatar.States.Count)
                throw new InvalidOperationException(
                    scenarioName + " produced " + frames.ToString(CultureInfo.InvariantCulture)
                    + " samples for " + Avatar.States.Count.ToString(CultureInfo.InvariantCulture) + " states");
            Figures = ShuttleScenarios.Measure(result);
        }

        internal string Text(string scenarioName, RunResult result, NativeIdentity native)
        {
            var text = new StringBuilder();
            text.Append(FormatLine).Append('\n');
            text.Append("channel harness\n");
            text.Append("scenario ").Append(scenarioName).Append('\n');
            // The course is the flat one (the shuttle scenario takes no slope),
            // as the avatar channels' zero-slope lines carry.
            text.Append("slope ").Append(F(0f)).Append('\n');
            text.Append("rate_hz ").Append(result.RateHz.ToString("R", CultureInfo.InvariantCulture)).Append('\n');
            text.Append("physics_rate_hz ").Append(result.PhysicsRateHz.ToString("R", CultureInfo.InvariantCulture)).Append('\n');
            // The span the lines cover: 686 heartbeats of 1/11 s, which is not a
            // whole number of seconds. The line is the same quotient the
            // avatar channels write; the shuttle replay reads `frames` and not
            // this.
            text.Append("duration ").Append((Avatar.States.Count / result.RateHz)
                .ToString("R", CultureInfo.InvariantCulture)).Append('\n');
            text.Append("frames ").Append(Avatar.States.Count.ToString(CultureInfo.InvariantCulture)).Append('\n');
            text.Append("reads 2\n");
            text.Append("vehicle_behaviour InWorldz\n");
            // The scenario's own constants as the bits the run used: the Rust
            // replay ports ShuttleScenarios' arithmetic and drives these, and
            // checks the header against its own before a line is compared.
            text.Append("shuttle ahead ").Append(F(Ahead)).Append('\n');
            text.Append("shuttle drop ").Append(F(Drop)).Append('\n');
            text.Append("shuttle deck_side ").Append(F(ShuttleScenarios.DeckSide)).Append('\n');
            text.Append("shuttle deck_thickness ").Append(F(ShuttleScenarios.DeckThickness)).Append('\n');
            text.Append("shuttle distance ").Append(F(ShuttleScenarios.Distance)).Append('\n');
            text.Append("shuttle cruise ").Append(F(ShuttleScenarios.Cruise)).Append('\n');
            text.Append("shuttle ramp ").Append(F(ShuttleScenarios.Ramp)).Append('\n');
            text.Append("shuttle min_speed ").Append(F(ShuttleScenarios.MinSpeed)).Append('\n');
            text.Append("shuttle linear_acceleration ").Append(F(ShuttleScenarios.LinearAcceleration)).Append('\n');
            text.Append("shuttle start_x ").Append(F(ShuttleScenarios.InRegionStartX)).Append('\n');
            text.Append("shuttle start_y ").Append(F(ShuttleScenarios.StartY)).Append('\n');
            text.Append("shuttle settle_seconds ").Append(F64(ShuttleScenarios.SettleSeconds)).Append('\n');
            text.Append("shuttle wait_seconds ").Append(F64(ShuttleScenarios.WaitSeconds)).Append('\n');
            text.Append("shuttle keyframe_interval ").Append(F64(ShuttleScenarios.KeyframeInterval)).Append('\n');
            text.Append("shuttle trail_seconds ").Append(F64(ShuttleScenarios.TrailSeconds)).Append('\n');
            // The shuttle scenario sets no Steady predicate, so both measures
            // are the NaN the harness reports; the lines are the avatar
            // channels' own and say so.
            text.Append("steady ").Append(F(result.Summary.SteadySpeed)).Append('\n');
            text.Append("steady_horizontal ").Append(F(result.Summary.SteadyHorizontalSpeed)).Append('\n');
            text.Append("baseline ").Append(Baseline).Append('\n');
            text.Append("heartbeat 1/11\n");
            text.Append("native_file ").Append(native.File).Append('\n');
            text.Append("native_size ").Append(native.Bytes.ToString(CultureInfo.InvariantCulture)).Append('\n');
            text.Append("native_sha256 ").Append(native.Sha256).Append('\n');
            text.Append("native_rid ").Append(native.Rid).Append('\n');
            text.Append("native_origin ").Append(native.Origin).Append('\n');
            text.Append("package ").Append(JoltNative.PackageId).Append('\n');
            text.Append("package_version ").Append(JoltNative.PackageVersion).Append('\n');
            AppendTerrain(text, 0f);
            text.Append(Avatar.CharacterBlock);
            foreach (string line in Avatar.States)
                text.Append(line).Append('\n');
            foreach (string line in Bodies)
                text.Append(line).Append('\n');
            for (int at = 0; at < result.Samples.Count; at++)
            {
                Sample sample = result.Samples[at];
                text.Append("sample dpx ").Append(F(sample.Position.X))
                    .Append(" dpy ").Append(F(sample.Position.Y))
                    .Append(" dpz ").Append(F(sample.Position.Z))
                    .Append(" opx ").Append(F(sample.Other.X))
                    .Append(" opy ").Append(F(sample.Other.Y))
                    .Append(" opz ").Append(F(sample.Other.Z))
                    .Append(" ovx ").Append(F(sample.OtherVelocity.X))
                    .Append(" ovy ").Append(F(sample.OtherVelocity.Y))
                    .Append(" ovz ").Append(F(sample.OtherVelocity.Z))
                    .Append(" active ").Append(sample.Active.ToString(CultureInfo.InvariantCulture))
                    .Append('\n');
            }
            text.Append("figure on_at_end ").Append(Figures.OnAtEnd ? "1" : "0").Append('\n');
            text.Append("figure lost_contact_t ").Append(F64(Figures.LostContactT)).Append('\n');
            text.Append("figure max_slide_back ").Append(F64(Figures.MaxSlideBack)).Append('\n');
            text.Append("figure max_ahead ").Append(F64(Figures.MaxAhead)).Append('\n');
            text.Append("figure end_distance ").Append(F64(Figures.EndDistance)).Append('\n');
            text.Append("figure speed_while_stopped ").Append(F64(Figures.SpeedWhileStopped)).Append('\n');
            text.Append("figure end_rel_z ").Append(F64(Figures.EndRelZ)).Append('\n');
            text.Append("figure deck_stop_t ").Append(F64(Figures.DeckStopT)).Append('\n');
            return text.ToString();
        }
    }

    // Q150 (P3.14d): the avatar position set. `SetCharacterTransform`
    // (JoltPhysicsBackend.cs 3795-3807) is the position set the actor's
    // `Position` setter (JoltCharacter.cs 281-293 — the teleport or direct set
    // ScenePresence writes) forwards while the character is valid: the guard
    // (`IsFinite` position, `IsUsable` orientation, 2033-2041) before the
    // table, the count (`CountRejectedNonFinite` 2044-2045, called at 3797),
    // then the position, the rotation and `Placed` under the gate — and no
    // velocity: a position set carries the velocity the character had.
    // `ReGroundCharacter` (3819-3839) is the stand that clears it: the
    // position, the controller's `LinearVelocity`, the record's
    // `MovedVelocity`, `HoverCarry` and `HoverRise` and `Placed`, under the
    // same gate. The actor's `ReGround` (298-307) has no guard of its own —
    // it stores the position as given, zeroes `_velocity` and
    // `_targetVelocity` and forwards; `PlaceBackOnGround` (311-319) places
    // the avatar at `objectNow + (_positionBeforeStep - objectBefore)`,
    // zeroes `_velocity`, keeps the walking request ("Its walking request
    // stays.", 310-311), forwards the same backend call and requests the
    // terse update (318 — `RequestPhysicsterseUpdate` fires the public
    // event at PhysicsActor.cs 184 and 329-332, counted here).
    //
    // The probe drives the pinned backend directly, as avatar-guard and
    // avatar-size do, and steps the record's own `StepCharacter` the way
    // avatar-mass and avatar-loose-gate do — no scenario, no terrain: one
    // 10 x 10 x 0.5 m ground box whose top is z = 0, created before the
    // character so it takes the first body handle as the Rust scene's ground
    // box does, and for the set-out case the fixed 2 m cube the harness's
    // stand-up-inside scenario stands (AvatarHitScenarios.cs
    // "avatar-stand-up-inside": the cube centred a centimetre over the
    // ground, the avatar written into its middle with no clearance check,
    // as ScenePresence.StandUp places one) — the row's "a live character,
    // not only the pure intent" (TASKS.md P3.14d). The placed set-out
    // (4287-4292), `SetClear` (4335-4343) and the refresh after it
    // (4312-4318) are recorded through the trace the pin fires at 4296:
    // `CharacterStepTrace` (5590) is internal, so its six fields are read
    // off the very sources the trace is built from — the controller position
    // before and after the step for the displacement (4285-4286:
    // `ch.Position - startPos`), the record's `StepVelocity`,
    // `MovedVelocity` and `Placed` as the trace carries them, and the step's
    // dt.
    //
    // Fourteen cases, each on its own backend so no case sees another's
    // character:
    //
    //   - `transform-carry` and `reground-clear` are the two stands of the
    //     velocity, through motion. Each creates the character three quarters
    //     of a metre up, steps it once so it falls with a real downward
    //     velocity, then writes: the position set a metre above where it
    //     stands, the reground to its own place. The position set carries the
    //     velocity — the controller's `LinearVelocity` and the record's
    //     `MovedVelocity` are the pre-write bits afterwards — and the next
    //     step falls on with it; the reground clears them and the next step
    //     falls from rest, its displacement a fraction of the carry's. A
    //     setter that cleared, or a reground that did not, moves a different
    //     number of metres here;
    //   - `set-out-inside` is the stand-up inside an obstacle, on the
    //     harness scenario's own placement: the cube centred at z = 1.01, the
    //     character written into its middle at z = 1.0, and the update that
    //     placed it sets it out — the trace reports the placement and a
    //     displacement past what the asked velocity takes it, with no speed
    //     reported across for that update — and the updates after leave it
    //     clear of the cube, never moving up faster than a tenth of a metre a
    //     second and no more than a centimetre across
    //     (`AvatarStandUpSetOutTests.cs`'s bounds, on the pin's own numbers);
    //   - `transform-rotate` is the rotation lane: the position set writes
    //     `rec.Character.Rotation` beside the position (3803), and the record
    //     reads a quarter turn about Z back, which the identity-only cases
    //     could not tell from a write that dropped it;
    //   - `transform-nan-position`, `transform-inf-position`,
    //     `transform-zero-orientation`, `transform-nan-orientation` and
    //     `reground-nan-position` are the refusals: the guard before the
    //     table (a NaN and the positive infinity — the pin's own `Bad` pair,
    //     NonFiniteGuardTests.cs 29 — for the position; the zero-length and
    //     the NaN-component quaternion for `IsUsable`), each counted once and
    //     each leaving the character exactly in the falling state the step
    //     before the write left it — the state lines ground "unchanged"
    //     against the pin, not against an assumption;
    //   - the five `actor-*` cases drive the pinned actor, as avatar-size
    //     does: a real `JoltCharacter` (the nine-parameter internal
    //     constructor, size 0.6 x 0.6 x 1.5, which `CapsuleFromSize` gives
    //     the same 0.45/0.3 capsule `CharacterDesc.Default` carries) against
    //     the live backend. `actor-set-finite` and `actor-set-nan` are the
    //     `Position` setter's guard and store (281-293): the finite set
    //     forwards and carries, the NaN is refused by the actor's own guard —
    //     which logs and does not count (NonFiniteGuard.cs 68-74), so the
    //     backend's rejection counter does not move and the previous position
    //     stays. `actor-reground` is the actor's un-bury over a walk request
    //     and a real controller velocity: both of the actor's velocity fields
    //     and the backend's three clear. `actor-reground-nan` is the case
    //     that tells the two guards apart: the actor has none, so it stores
    //     the NaN in `_position` and clears its own velocities while the
    //     backend counts the refusal and leaves the character.
    //     `actor-placeback` is the carry-back: the drain
    //     (`ApplyCharacterState`, 183-212) first, so `_positionBeforeStep`
    //     and a real `_velocity` exist, then `PlaceBackOnGround` over a
    //     support that was set back — the exact float association
    //     `objectNow + (positionBeforeStep - objectBefore)`, `_velocity`
    //     cleared, the walking request kept, the backend call made and the
    //     terse update requested once.
    //
    // The descriptor's user data continues the backend-probe series (the size
    // probe runs 4245). Two reads must match. The pinned checkout is not
    // modified.
    const uint PositionProbeUserData = 4246u;
    const float PositionProbeDt = 1f / 11f;
    const float PositionProbeX = 128f;
    const float PositionProbeY = 128f;
    // The creation centre: the default capsule's stand half is 0.75, so the
    // feet stand 0.75 m over the ground box's top at z = 0.
    const float PositionProbeCreateZ = 1.5f;
    const float PositionProbeGroundHalfX = 5f;
    const float PositionProbeGroundHalfZ = 0.25f;
    const float PositionProbeGroundZ = -0.25f;
    // The obstacle: a 2 m cube centred a centimetre over the ground box's top,
    // the harness scenario's placement (AvatarHitScenarios.cs adds it at
    // ground + 1.01), spanning z 0.01..2.01.
    const float PositionProbeObstacleHalf = 1f;
    const float PositionProbeObstacleZ = 1.01f;
    // The harness scenario writes the avatar into the cube's middle at
    // ground + 1 (AvatarHitScenarios.cs "avatar-stand-up-inside").
    const float PositionProbeInsideZ = 1.0f;
    // The quarter turn about Z the rotation case writes: the f32 nearest the
    // sine and the cosine of 45 degrees.
    const float PositionProbeTurnZ = 0.70710678f;
    // The actor cases' size: `CapsuleFromSize` over (0.6, 0.6, 1.5) gives the
    // 0.45/0.3 capsule `CharacterDesc.Default` carries.
    const float PositionProbeActorX = 0.6f;
    const float PositionProbeActorY = 0.6f;
    const float PositionProbeActorZ = 1.5f;
    // The walking request the actor cases keep: a walk's worth in the record's
    // units.
    const float PositionProbeWalk = 3.2f;
    // The probe's box contact knobs, written into the header from these same
    // values so the run is described by its own header (the push-box rule).
    const float PositionProbeBoxFriction = 0.6f;
    const float PositionProbeBoxRestitution = 0.5f;
    // The drain's synthetic state for the place-back case: the avatar a step
    // has carried down at two metres a second.
    const float PositionProbeDrainVz = -2f;

    static readonly Num.Quaternion PositionProbeIdentity = new Num.Quaternion(0f, 0f, 0f, 1f);
    static readonly Num.Quaternion PositionProbeZero = new Num.Quaternion(0f, 0f, 0f, 0f);
    static readonly Num.Quaternion PositionProbeTurned =
        new Num.Quaternion(0f, 0f, PositionProbeTurnZ, PositionProbeTurnZ);
    static readonly Num.Quaternion PositionProbeNaNComponent =
        new Num.Quaternion(0f, float.NaN, 0f, 1f);

    static string AvatarPositionText()
    {
        string first = CaptureAvatarPosition();
        string second = CaptureAvatarPosition();
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("avatar-position recording differed between two reads");
        return first;
    }

    static string CaptureAvatarPosition()
    {
        NativeIdentity native = RequireAnchor();
        var text = new StringBuilder();
        text.Append("format 1\n");
        text.Append("channel backend\n");
        text.Append("scenario avatar-position\n");
        text.Append("baseline ").Append(Baseline).Append('\n');
        text.Append("source JoltPhysicsBackend.cs 3795-3807\n");
        text.Append("source_regound JoltPhysicsBackend.cs 3819-3839\n");
        text.Append("source_guard JoltPhysicsBackend.cs 2033-2041\n");
        text.Append("source_count JoltPhysicsBackend.cs 2044-2045\n");
        text.Append("source_setout JoltPhysicsBackend.cs 4285-4297\n");
        text.Append("source_setclear JoltPhysicsBackend.cs 4335-4343\n");
        text.Append("source_trace JoltPhysicsBackend.cs 4296\n");
        text.Append("source_trace_record JoltPhysicsBackend.cs 5590\n");
        text.Append("source_actor_position JoltCharacter.cs 281-293\n");
        text.Append("source_actor_reground JoltCharacter.cs 298-307\n");
        text.Append("source_actor_placeback JoltCharacter.cs 311-319\n");
        text.Append("source_drain JoltCharacter.cs 183-212\n");
        text.Append("native_file ").Append(native.File).Append('\n');
        text.Append("native_size ").Append(native.Bytes.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("native_sha256 ").Append(native.Sha256).Append('\n');
        text.Append("native_rid ").Append(native.Rid).Append('\n');
        text.Append("native_origin ").Append(native.Origin).Append('\n');
        text.Append("dt ").Append(F(PositionProbeDt)).Append('\n');
        text.Append("ground_half ")
            .Append(F(PositionProbeGroundHalfX)).Append(' ').Append(F(PositionProbeGroundHalfX))
            .Append(' ').Append(F(PositionProbeGroundHalfZ)).Append('\n');
        text.Append("ground_pos ")
            .Append(F(PositionProbeX)).Append(' ').Append(F(PositionProbeY))
            .Append(' ').Append(F(PositionProbeGroundZ)).Append('\n');
        text.Append("obstacle_half ").Append(F(PositionProbeObstacleHalf)).Append(' ')
            .Append(F(PositionProbeObstacleHalf)).Append(' ').Append(F(PositionProbeObstacleHalf)).Append('\n');
        text.Append("obstacle_pos ")
            .Append(F(PositionProbeX)).Append(' ').Append(F(PositionProbeY))
            .Append(' ').Append(F(PositionProbeObstacleZ)).Append('\n');
        text.Append("ground_friction ").Append(F(PositionProbeBoxFriction)).Append('\n');
        text.Append("ground_restitution ").Append(F(PositionProbeBoxRestitution)).Append('\n');
        text.Append("obstacle_friction ").Append(F(PositionProbeBoxFriction)).Append('\n');
        text.Append("obstacle_restitution ").Append(F(PositionProbeBoxRestitution)).Append('\n');
        text.Append("inside_z ").Append(F(PositionProbeInsideZ)).Append('\n');
        text.Append("user_data ").Append(PositionProbeUserData.ToString(CultureInfo.InvariantCulture)).Append('\n');
        // The descriptor the backend cases create from: `CharacterDesc.Default`
        // at the creation centre, the same block the guard and mass probes
        // write. The set-out case creates beside the obstacle and names its
        // own `create_pos`; the actor cases build their descriptor through the
        // actor and record it per case.
        CharacterDesc desc = CharacterDesc.Default;
        desc.Position = new Num.Vector3(PositionProbeX, PositionProbeY, PositionProbeCreateZ);
        desc.UserData = PositionProbeUserData;
        AppendPushDesc(text, desc);

        AppendPositionCarry(text);
        AppendPositionRegroundClear(text);
        AppendPositionSetOut(text);
        AppendPositionRotate(text);
        AppendPositionPositionReject(text, "transform-nan-position",
            new Num.Vector3(float.NaN, PositionProbeY, PositionProbeCreateZ));
        AppendPositionPositionReject(text, "transform-inf-position",
            new Num.Vector3(float.PositiveInfinity, PositionProbeY, PositionProbeCreateZ));
        AppendPositionOrientationReject(text, "transform-zero-orientation", PositionProbeZero);
        AppendPositionOrientationReject(text, "transform-nan-orientation", PositionProbeNaNComponent);
        AppendPositionRegroundReject(text);
        AppendActorSetFinite(text);
        AppendActorSetNan(text);
        AppendActorReground(text);
        AppendActorRegroundNan(text);
        AppendActorPlaceBack(text);

        ConfirmLoaded(native);
        return text.ToString().Replace("\r\n", "\n");
    }

    // ---- The cases' scene and reads --------------------------------------

    /// <summary>One case's scene and character: the backend, the character and
    /// its record, the reflected step, and the obstacle's raw Jolt body id when
    /// the case has one — the same numbering the controller's `GroundBodyId`
    /// reads, so the replay can say the ground after the set-out is not the
    /// obstacle. Every case runs on its own backend, as avatar-size's cases do.
    /// The ground box is created first so it takes the first body handle as the
    /// Rust scene's ground box does, and the obstacle, when the case has one,
    /// before the character.</summary>
    private readonly record struct PositionCase(
        JoltPhysicsBackend Backend,
        CharacterId Id,
        object Rec,
        object Controller,
        MethodInfo Step,
        uint ObstacleJolt);

    static PositionCase NewPositionCase(bool obstacle, Num.Vector3? createOverride = null)
    {
        var settings = PhysicsBackendSettings.Default;
        var backend = new JoltPhysicsBackend();
        try
        {
            backend.Initialize(settings);
            AppendProbeGround(backend);
            uint obstacleJolt = 0;
            if (obstacle)
                obstacleJolt = NativeBodyIdOf(backend, AppendProbeObstacle(backend));
            CharacterDesc desc = CharacterDesc.Default;
            desc.Position = createOverride ?? new Num.Vector3(PositionProbeX, PositionProbeY, PositionProbeCreateZ);
            desc.UserData = PositionProbeUserData;
            CharacterId id = backend.CreateCharacter(desc);
            if (!id.IsValid)
                throw new InvalidOperationException("the position probe's character was refused");
            object rec = CharacterRecordOf(backend, id);
            object controller = Member(rec, "Character")
                ?? throw new InvalidOperationException("the position probe's controller is missing");
            MethodInfo step = typeof(JoltPhysicsBackend)
                    .GetMethod("StepCharacter", BindingFlags.Instance | BindingFlags.NonPublic)
                ?? throw new InvalidOperationException("StepCharacter is missing");
            return new PositionCase(backend, id, rec, controller, step, obstacleJolt);
        }
        catch
        {
            backend.Dispose();
            throw;
        }
    }

    // The ground: the loose-gate probe's own 10 x 10 x 0.5 m static box, its
    // top at z = 0, under the case's x and y.
    static BodyId AppendProbeGround(JoltPhysicsBackend backend)
    {
        ShapeId groundShape = backend.CreateBoxShape(new Num.Vector3(
            PositionProbeGroundHalfX, PositionProbeGroundHalfX, PositionProbeGroundHalfZ));
        BodyDesc groundDesc = BodyDesc.Default;
        groundDesc.Shape = groundShape;
        groundDesc.Position = new Num.Vector3(PositionProbeX, PositionProbeY, PositionProbeGroundZ);
        groundDesc.MotionType = BodyMotionType.Static;
        groundDesc.Layer = PhysicsLayer.Static;
        groundDesc.Friction = PositionProbeBoxFriction;
        groundDesc.Restitution = PositionProbeBoxRestitution;
        BodyId ground = backend.CreateBody(groundDesc);
        if (!ground.IsValid)
            throw new InvalidOperationException("the position probe's ground box was refused");
        return ground;
    }

    // The obstacle: the fixed 2 m cube the harness scenario stands, centred a
    // centimetre over the ground box's top.
    static BodyId AppendProbeObstacle(JoltPhysicsBackend backend)
    {
        ShapeId obstacleShape = backend.CreateBoxShape(new Num.Vector3(
            PositionProbeObstacleHalf, PositionProbeObstacleHalf, PositionProbeObstacleHalf));
        BodyDesc obstacleDesc = BodyDesc.Default;
        obstacleDesc.Shape = obstacleShape;
        obstacleDesc.Position = new Num.Vector3(
            PositionProbeX, PositionProbeY, PositionProbeObstacleZ);
        obstacleDesc.MotionType = BodyMotionType.Static;
        obstacleDesc.Layer = PhysicsLayer.Static;
        obstacleDesc.Friction = PositionProbeBoxFriction;
        obstacleDesc.Restitution = PositionProbeBoxRestitution;
        BodyId obstacle = backend.CreateBody(obstacleDesc);
        if (!obstacle.IsValid)
            throw new InvalidOperationException("the position probe's obstacle was refused");
        return obstacle;
    }

    // The body's raw Jolt id — the record's `NativeBodyId` (5490), the same
    // numbering the controller's `GroundBodyId` reads — through the backend's
    // own body table, the reflection `CharacterRecordOf` runs over the
    // character table.
    static uint NativeBodyIdOf(JoltPhysicsBackend backend, BodyId body)
    {
        object table = Member(backend, "_bodies");
        MethodInfo tryGet = table.GetType().GetMethod("TryGet", Inst)
            ?? throw new InvalidOperationException("body TryGet is missing");
        object[] args = { body.Value, null };
        if (tryGet.Invoke(table, args) is not bool found || !found || args[1] == null)
            throw new InvalidOperationException("the body record is missing");
        return (uint)Member(args[1], "NativeBodyId");
    }

    /// <summary>One step of the record's own `StepCharacter`, read the way the
    /// trace at 4296 is built: the controller position and the record's
    /// `Placed` before it, and the controller pose, the record's
    /// `StepVelocity`, `MovedVelocity` and `Placed` and the controller's
    /// ground state after it. The displacement is `ch.Position - startPos`
    /// (4285-4286) over the two reads.</summary>
    private readonly record struct PositionStep(
        Num.Vector3 PrePos,
        Num.Vector3 Pos,
        Num.Vector3 Vel,
        Num.Vector3 Moved,
        Num.Vector3 Asked,
        bool PrePlaced,
        bool Placed,
        uint Ground,
        bool Supported,
        string GState)
    {
        public Num.Vector3 Displacement => Pos - PrePos;
    }

    static PositionStep RunPositionStep(PositionCase c)
    {
        Num.Vector3 prePos = (Num.Vector3)Member(c.Controller, "Position");
        bool prePlaced = (bool)Member(c.Rec, "Placed");
        c.Step.Invoke(c.Backend, new object[] { c.Rec, PositionProbeDt });
        Num.Vector3 pos = (Num.Vector3)Member(c.Controller, "Position");
        Num.Vector3 vel = (Num.Vector3)Member(c.Controller, "LinearVelocity");
        Num.Vector3 moved = (Num.Vector3)Member(c.Rec, "MovedVelocity");
        Num.Vector3 asked = (Num.Vector3)Member(c.Rec, "StepVelocity");
        bool placed = (bool)Member(c.Rec, "Placed");
        uint ground = (uint)Member(c.Controller, "GroundBodyId");
        bool supported = (bool)Member(c.Controller, "IsSupported");
        string gstate = Member(c.Controller, "GroundState")!.ToString()
            ?? throw new InvalidOperationException("the ground state is missing");
        return new PositionStep(prePos, pos, vel, moved, asked, prePlaced, placed, ground, supported, gstate);
    }

    /// <summary>One step's state and trace lines under the prefix `s<i>`: the
    /// state the drain would read, and the trace the step fired, off the
    /// sources the pin builds it from. `t<i>_placed` is the trace's `Placed`
    /// field — the flag as the trace carries it at 4296, which is the flag the
    /// step started with; the backend clears it after the trace (4297), which
    /// is what `s<i>_placed` (the record's flag after the step) shows.</summary>
    static void AppendStepFields(StringBuilder text, int index, PositionStep s)
    {
        string sKey = "s" + index.ToString(CultureInfo.InvariantCulture);
        text.Append("  ").Append(sKey).Append("_pos ");
        AppendVecWords(text, s.Pos);
        text.Append('\n');
        text.Append("  ").Append(sKey).Append("_vel ");
        AppendVecWords(text, s.Vel);
        text.Append('\n');
        text.Append("  ").Append(sKey).Append("_moved ");
        AppendVecWords(text, s.Moved);
        text.Append('\n');
        text.Append("  ").Append(sKey).Append("_asked ");
        AppendVecWords(text, s.Asked);
        text.Append('\n');
        text.Append("  ").Append(sKey).Append("_placed ")
            .Append(AvatarCapture.Bit(s.Placed)).Append('\n');
        text.Append("  ").Append(sKey).Append("_ground ")
            .Append(s.Ground.ToString("X8", CultureInfo.InvariantCulture)).Append('\n');
        text.Append("  ").Append(sKey).Append("_supported ")
            .Append(AvatarCapture.Bit(s.Supported)).Append('\n');
        text.Append("  ").Append(sKey).Append("_gstate ")
            .Append(s.GState).Append('\n');
        string t = "t" + index.ToString(CultureInfo.InvariantCulture);
        text.Append("  ").Append(t).Append("_placed ").Append(AvatarCapture.Bit(s.PrePlaced)).Append('\n');
        text.Append("  ").Append(t).Append("_disp ");
        AppendVecWords(text, s.Displacement);
        text.Append('\n');
        text.Append("  ").Append(t).Append("_asked ");
        AppendVecWords(text, s.Asked);
        text.Append('\n');
        text.Append("  ").Append(t).Append("_reported ");
        AppendVecWords(text, s.Moved);
        text.Append('\n');
        text.Append("  ").Append(t).Append("_seconds ").Append(F(PositionProbeDt)).Append('\n');
    }

    /// <summary>The record's and the controller's state after one write, under
    /// the prefix `w`: the pose the position set or the reground leaves, the
    /// velocity lanes the case turns on, the placed flag and the ground state.
    /// The reground's other two lanes — `HoverCarry` and `HoverRise` (3833-
    /// 3834) — are not written: nothing here sets a hover, so they read the
    /// zeros the record was created with and the recording does not carry
    /// them.</summary>
    static void AppendWriteState(StringBuilder text, PositionCase c)
    {
        Num.Vector3 pos = (Num.Vector3)Member(c.Controller, "Position");
        Num.Quaternion rot = (Num.Quaternion)Member(c.Controller, "Rotation");
        Num.Vector3 vel = (Num.Vector3)Member(c.Controller, "LinearVelocity");
        Num.Vector3 moved = (Num.Vector3)Member(c.Rec, "MovedVelocity");
        Num.Vector3 asked = (Num.Vector3)Member(c.Rec, "StepVelocity");
        bool placed = (bool)Member(c.Rec, "Placed");
        uint ground = (uint)Member(c.Controller, "GroundBodyId");
        bool supported = (bool)Member(c.Controller, "IsSupported");
        string gstate = Member(c.Controller, "GroundState")!.ToString()
            ?? throw new InvalidOperationException("the ground state is missing");
        text.Append("  w_pos ");
        AppendVecWords(text, pos);
        text.Append('\n');
        text.Append("  w_rot ");
        AppendQuatWords(text, rot);
        text.Append('\n');
        text.Append("  w_vel ");
        AppendVecWords(text, vel);
        text.Append('\n');
        text.Append("  w_moved ");
        AppendVecWords(text, moved);
        text.Append('\n');
        text.Append("  w_asked ");
        AppendVecWords(text, asked);
        text.Append('\n');
        text.Append("  w_placed ").Append(AvatarCapture.Bit(placed)).Append('\n');
        text.Append("  w_ground ").Append(ground.ToString("X8", CultureInfo.InvariantCulture)).Append('\n');
        text.Append("  w_supported ").Append(AvatarCapture.Bit(supported)).Append('\n');
        text.Append("  w_gstate ").Append(gstate).Append('\n');
    }

    /// <summary>The state before a write, under the prefix `b`: the same lanes
    /// `w` reads, so the rotate case's write is grounded against what it
    /// changed and not only against the constants.</summary>
    static void AppendBeforeState(StringBuilder text, PositionCase c)
    {
        Num.Vector3 pos = (Num.Vector3)Member(c.Controller, "Position");
        Num.Quaternion rot = (Num.Quaternion)Member(c.Controller, "Rotation");
        Num.Vector3 vel = (Num.Vector3)Member(c.Controller, "LinearVelocity");
        Num.Vector3 moved = (Num.Vector3)Member(c.Rec, "MovedVelocity");
        bool placed = (bool)Member(c.Rec, "Placed");
        text.Append("  b_pos ");
        AppendVecWords(text, pos);
        text.Append('\n');
        text.Append("  b_rot ");
        AppendQuatWords(text, rot);
        text.Append('\n');
        text.Append("  b_vel ");
        AppendVecWords(text, vel);
        text.Append('\n');
        text.Append("  b_moved ");
        AppendVecWords(text, moved);
        text.Append('\n');
        text.Append("  b_placed ").Append(AvatarCapture.Bit(placed)).Append('\n');
    }

    static void AppendRejected(StringBuilder text, string key, long value)
    {
        text.Append("  ").Append(key).Append(' ')
            .Append(value.ToString(CultureInfo.InvariantCulture)).Append('\n');
    }

    static void AppendQuatWords(StringBuilder text, Num.Quaternion value)
    {
        text.Append(F(value.X)).Append(' ').Append(F(value.Y)).Append(' ')
            .Append(F(value.Z)).Append(' ').Append(F(value.W));
    }

    // ---- The backend cases ------------------------------------------------

    /// <summary>`transform-carry`: the position set carries the velocity. One
    /// step falls the character, the set moves it a metre up, the controller's
    /// velocity is the pre-write bits afterwards, and the next step falls on
    /// with the carried speed.</summary>
    static void AppendPositionCarry(StringBuilder text)
    {
        PositionCase c = NewPositionCase(obstacle: false);
        try
        {
            text.Append("case transform-carry\n");
            AppendStepFields(text, 0, RunPositionStep(c));
            Num.Vector3 to = new Num.Vector3(PositionProbeX, PositionProbeY, PositionProbeCreateZ + 1f);
            c.Backend.SetCharacterTransform(c.Id, to, PositionProbeIdentity);
            text.Append("  write_pos ");
            AppendVecWords(text, to);
            text.Append('\n');
            text.Append("  write_rot ");
            AppendQuatWords(text, PositionProbeIdentity);
            text.Append('\n');
            AppendWriteState(text, c);
            AppendStepFields(text, 1, RunPositionStep(c));
        }
        finally
        {
            c.Backend.Dispose();
        }
    }

    /// <summary>`reground-clear`: the reground clears the velocity. The same
    /// fall, the reground back to the character's own place, every lane the
    /// backend zeroes (3829-3835) at zero, and the next step falls from
    /// rest.</summary>
    static void AppendPositionRegroundClear(StringBuilder text)
    {
        PositionCase c = NewPositionCase(obstacle: false);
        try
        {
            text.Append("case reground-clear\n");
            AppendStepFields(text, 0, RunPositionStep(c));
            Num.Vector3 to = new Num.Vector3(PositionProbeX, PositionProbeY, PositionProbeCreateZ);
            c.Backend.ReGroundCharacter(c.Id, to);
            text.Append("  write_pos ");
            AppendVecWords(text, to);
            text.Append('\n');
            AppendWriteState(text, c);
            AppendStepFields(text, 1, RunPositionStep(c));
        }
        finally
        {
            c.Backend.Dispose();
        }
    }

    /// <summary>`set-out-inside`: the stand-up inside an obstacle, on the
    /// harness scenario's own placement (AvatarHitScenarios.cs
    /// "avatar-stand-up-inside": the cube at ground + 1.01, the avatar written
    /// at ground + 1). The character is set into the cube's middle and the
    /// update that placed it sets it out: the trace's displacement past the
    /// asked velocity's, no speed reported across for that update, the ground
    /// not the obstacle afterwards, and the updates after it clear of the
    /// cube, never up faster than 0.1 m/s and no more than 0.01 m across
    /// (`AvatarStandUpSetOutTests.cs`'s bounds).</summary>
    static void AppendPositionSetOut(StringBuilder text)
    {
        // Beside the obstacle, in the air: the cube spans x 127..129, so the
        // creation centre clears it by 1.2 m of capsule surface.
        Num.Vector3 create = new Num.Vector3(PositionProbeX - 2.5f, PositionProbeY, PositionProbeCreateZ);
        PositionCase c = NewPositionCase(obstacle: true, createOverride: create);
        try
        {
            text.Append("case set-out-inside\n");
            text.Append("  create_pos ");
            AppendVecWords(text, create);
            text.Append('\n');
            text.Append("  obstacle_jolt ")
                .Append(c.ObstacleJolt.ToString("X8", CultureInfo.InvariantCulture)).Append('\n');
            AppendStepFields(text, 0, RunPositionStep(c));
            Num.Vector3 into = new Num.Vector3(PositionProbeX, PositionProbeY, PositionProbeInsideZ);
            c.Backend.SetCharacterTransform(c.Id, into, PositionProbeIdentity);
            text.Append("  write_pos ");
            AppendVecWords(text, into);
            text.Append('\n');
            text.Append("  write_rot ");
            AppendQuatWords(text, PositionProbeIdentity);
            text.Append('\n');
            AppendWriteState(text, c);
            AppendStepFields(text, 1, RunPositionStep(c));
            AppendStepFields(text, 2, RunPositionStep(c));
            AppendStepFields(text, 3, RunPositionStep(c));
        }
        finally
        {
            c.Backend.Dispose();
        }
    }

    /// <summary>`transform-rotate`: the rotation lane. The set writes
    /// `rec.Character.Rotation` beside the position (3803); a quarter turn
    /// about Z reads back off the controller, which the identity-only cases
    /// could not tell from a write that dropped it.</summary>
    static void AppendPositionRotate(StringBuilder text)
    {
        PositionCase c = NewPositionCase(obstacle: false);
        try
        {
            text.Append("case transform-rotate\n");
            AppendBeforeState(text, c);
            Num.Vector3 to = new Num.Vector3(PositionProbeX, PositionProbeY, PositionProbeCreateZ + 1.5f);
            c.Backend.SetCharacterTransform(c.Id, to, PositionProbeTurned);
            text.Append("  write_pos ");
            AppendVecWords(text, to);
            text.Append('\n');
            text.Append("  write_rot ");
            AppendQuatWords(text, PositionProbeTurned);
            text.Append('\n');
            AppendWriteState(text, c);
        }
        finally
        {
            c.Backend.Dispose();
        }
    }

    /// <summary>One refusal of the position set: the guard before the table
    /// (3797), the count (2044-2045) and the character left exactly in the
    /// falling state the step before the write left it — the `s0` lines are
    /// the ground for "unchanged", so a refusal that still moved the
    /// character, or counted, reads differently here.</summary>
    static void AppendPositionPositionReject(StringBuilder text, string name, Num.Vector3 to)
    {
        PositionCase c = NewPositionCase(obstacle: false);
        try
        {
            text.Append("case ").Append(name).Append('\n');
            AppendStepFields(text, 0, RunPositionStep(c));
            long before = c.Backend.GetCapacityStats().RejectedNonFinite;
            c.Backend.SetCharacterTransform(c.Id, to, PositionProbeIdentity);
            text.Append("  write_pos ");
            AppendVecWords(text, to);
            text.Append('\n');
            text.Append("  write_rot ");
            AppendQuatWords(text, PositionProbeIdentity);
            text.Append('\n');
            AppendWriteState(text, c);
            AppendRejected(text, "rejected_before", before);
            AppendRejected(text, "rejected_after", c.Backend.GetCapacityStats().RejectedNonFinite);
        }
        finally
        {
            c.Backend.Dispose();
        }
    }

    /// <summary>The orientation lane's refusal: `IsUsable` (2038-2041) refuses
    /// a zero-length and a non-finite-component quaternion, counted like the
    /// position's, with the position left where the step before the write left
    /// it.</summary>
    static void AppendPositionOrientationReject(StringBuilder text, string name, Num.Quaternion rot)
    {
        PositionCase c = NewPositionCase(obstacle: false);
        try
        {
            text.Append("case ").Append(name).Append('\n');
            AppendStepFields(text, 0, RunPositionStep(c));
            long before = c.Backend.GetCapacityStats().RejectedNonFinite;
            Num.Vector3 to = new Num.Vector3(PositionProbeX, PositionProbeY, PositionProbeCreateZ + 1.5f);
            c.Backend.SetCharacterTransform(c.Id, to, rot);
            text.Append("  write_pos ");
            AppendVecWords(text, to);
            text.Append('\n');
            text.Append("  write_rot ");
            AppendQuatWords(text, rot);
            text.Append('\n');
            AppendWriteState(text, c);
            AppendRejected(text, "rejected_before", before);
            AppendRejected(text, "rejected_after", c.Backend.GetCapacityStats().RejectedNonFinite);
        }
        finally
        {
            c.Backend.Dispose();
        }
    }

    /// <summary>`reground-nan-position`: the reground's own refusal (3821),
    /// counted once, the character left in the falling state the step before
    /// the write left it and its velocity lanes untouched — the clear only
    /// runs on an accepted write.</summary>
    static void AppendPositionRegroundReject(StringBuilder text)
    {
        PositionCase c = NewPositionCase(obstacle: false);
        try
        {
            text.Append("case reground-nan-position\n");
            AppendStepFields(text, 0, RunPositionStep(c));
            long before = c.Backend.GetCapacityStats().RejectedNonFinite;
            Num.Vector3 to = new Num.Vector3(float.NaN, PositionProbeY, PositionProbeCreateZ);
            c.Backend.ReGroundCharacter(c.Id, to);
            text.Append("  write_pos ");
            AppendVecWords(text, to);
            text.Append('\n');
            AppendWriteState(text, c);
            AppendRejected(text, "rejected_before", before);
            AppendRejected(text, "rejected_after", c.Backend.GetCapacityStats().RejectedNonFinite);
        }
        finally
        {
            c.Backend.Dispose();
        }
    }

    // ---- The actor cases ---------------------------------------------------
    //
    // A real `JoltCharacter` over the live backend, as avatar-size builds one:
    // the nine-parameter internal constructor (JoltCharacter.cs 93-94) against
    // an uninitialised `JoltScene` for the one module field the create reads
    // (`AvatarJumpSpeed`, 163). The actor cases step the record the same way;
    // the actor's own members go through reflection, as the size case's
    // setter does through the property.

    static Type PositionActorType() =>
        typeof(JoltScene).Assembly.GetType("OpenSim.Region.PhysicsModules.Jolt.JoltCharacter", true);

    static object NewPositionActor(
        Type actorType,
        JoltPhysicsBackend backend,
        Num.Vector3 position,
        Num.Vector3 size,
        uint userData)
    {
        ConstructorInfo ctor = actorType
            .GetConstructors(BindingFlags.Instance | BindingFlags.NonPublic)
            .Single(candidate => candidate.GetParameters().Length == 9);
        ParameterInfo[] parameters = ctor.GetParameters();
        var scene = new JoltScene();
        typeof(JoltScene).GetField("_regionSizeX", BindingFlags.Instance | BindingFlags.NonPublic)!.SetValue(scene, 256);
        typeof(JoltScene).GetField("_regionSizeY", BindingFlags.Instance | BindingFlags.NonPublic)!.SetValue(scene, 256);
        object[] args = new object[9];
        args[0] = scene;
        args[1] = backend;
        args[2] = userData;
        args[3] = "Position Probe";
        args[4] = Activator.CreateInstance(parameters[4].ParameterType, position.X, position.Y, position.Z)!;
        args[5] = Activator.CreateInstance(parameters[5].ParameterType, size.X, size.Y, size.Z)!;
        args[6] = 0f;
        args[7] = false;
        args[8] = false;
        try
        {
            return ctor.Invoke(args);
        }
        catch (TargetInvocationException exception)
        {
            throw exception.InnerException ?? exception;
        }
    }

    /// <summary>The actor's case: the backend, the actor and its public base
    /// (the terse-update event's owner), its character, record and controller,
    /// the reflected step, and the terse-update count.</summary>
    private readonly record struct PositionActor(
        JoltPhysicsBackend Backend,
        object Actor,
        PhysicsActor Base,
        CharacterId Id,
        object Rec,
        object Controller,
        MethodInfo Step,
        int[] Terse)
    {
        public int TerseCount => Terse[0];
    }

    static PositionActor NewPositionActorCase()
    {
        var settings = PhysicsBackendSettings.Default;
        var backend = new JoltPhysicsBackend();
        try
        {
            backend.Initialize(settings);
            AppendProbeGround(backend);
            Type actorType = PositionActorType();
            var terse = new int[1];
            object actor = NewPositionActor(
                actorType,
                backend,
                new Num.Vector3(PositionProbeX, PositionProbeY, PositionProbeCreateZ),
                new Num.Vector3(PositionProbeActorX, PositionProbeActorY, PositionProbeActorZ),
                PositionProbeUserData);
            PhysicsActor baseActor = (PhysicsActor)actor;
            baseActor.OnRequestTerseUpdate += () => terse[0]++;
            CharacterId id = (CharacterId)ActorValue(actorType, actor, "_character");
            if (!id.IsValid)
                throw new InvalidOperationException("the position probe's actor character was refused");
            object rec = CharacterRecordOf(backend, id);
            object controller = Member(rec, "Character")
                ?? throw new InvalidOperationException("the position probe's actor controller is missing");
            MethodInfo step = typeof(JoltPhysicsBackend)
                    .GetMethod("StepCharacter", BindingFlags.Instance | BindingFlags.NonPublic)
                ?? throw new InvalidOperationException("StepCharacter is missing");
            return new PositionActor(backend, actor, baseActor, id, rec, controller, step, terse);
        }
        catch
        {
            backend.Dispose();
            throw;
        }
    }

    /// <summary>The actor's own state under the prefix `a0` (before) or `a1`
    /// (after): `_position`, `_velocity`, `_targetVelocity`,
    /// `_positionBeforeStep` and the terse-update count.</summary>
    static void AppendActorState(StringBuilder text, string prefix, Type actorType, object actor, PositionActor c)
    {
        Num.Vector3 position = ToNum((Vector3)ActorValue(actorType, actor, "_position"));
        Num.Vector3 velocity = ToNum((Vector3)ActorValue(actorType, actor, "_velocity"));
        Num.Vector3 target = ToNum((Vector3)ActorValue(actorType, actor, "_targetVelocity"));
        Num.Vector3 beforeStep = ToNum((Vector3)ActorValue(actorType, actor, "_positionBeforeStep"));
        text.Append("  ").Append(prefix).Append("_pos ");
        AppendVecWords(text, position);
        text.Append('\n');
        text.Append("  ").Append(prefix).Append("_vel ");
        AppendVecWords(text, velocity);
        text.Append('\n');
        text.Append("  ").Append(prefix).Append("_target ");
        AppendVecWords(text, target);
        text.Append('\n');
        text.Append("  ").Append(prefix).Append("_before_step ");
        AppendVecWords(text, beforeStep);
        text.Append('\n');
        text.Append("  ").Append(prefix).Append("_terse ")
            .Append(c.TerseCount.ToString(CultureInfo.InvariantCulture)).Append('\n');
    }

    /// <summary>The descriptor the actor's create built, for the Rust replay
    /// to rebuild through `marker_descriptor` and compare, as the size probe's
    /// cases do.</summary>
    static void AppendActorDesc(StringBuilder text, PositionActor c)
    {
        text.Append("  a_size ");
        text.Append(F(PositionProbeActorX)).Append(' ').Append(F(PositionProbeActorY)).Append(' ')
            .Append(F(PositionProbeActorZ)).Append('\n');
        text.Append("  a_desc_position ");
        text.Append(F(PositionProbeX)).Append(' ').Append(F(PositionProbeY)).Append(' ')
            .Append(F(PositionProbeCreateZ)).Append('\n');
        // The orientation lane is the actor's own field, read through the same
        // reflection helper as `_position` and its siblings in
        // `AppendActorState`. `CreateCharacterInternal` assigns
        // `desc.Orientation = ToS(_orientation)` (JoltCharacter.cs 159) from
        // the field the initialiser at 47 sets, and the `Orientation` setter
        // (328-336) is its only writer — which none of these five cases call.
        // `PushMovement` (239-249) sends the intent only, the drain
        // (`ApplyCharacterState` 183-212) writes position, velocity and the
        // ground state, and `KeepInRegion` (218-232) reads the facing to
        // forward it without touching it. So the recording carries the pin's
        // value and `record-verify` goes red if that initialiser ever moves; a
        // literal written here would have recorded identity whatever the pin
        // did, and the replay's pass-through assert could not notice.
        Num.Quaternion orientation =
            ToNum((Quaternion)ActorValue(c.Actor.GetType(), c.Actor, "_orientation"));
        text.Append("  a_desc_orientation ");
        AppendQuatWords(text, orientation);
        text.Append('\n');
        text.Append("  a_half_height ").Append(F((float)Member(c.Rec, "CapsuleHalfHeight"))).Append('\n');
        text.Append("  a_radius ").Append(F((float)Member(c.Rec, "CapsuleRadius"))).Append('\n');
        text.Append("  a_mass ").Append(F((float)Member(c.Rec, "Mass"))).Append('\n');
        text.Append("  a_friction ").Append(F(CharacterDesc.Default.Friction)).Append('\n');
        text.Append("  a_slope ").Append(F((float)Member(c.Rec, "MaxSlopeAngle"))).Append('\n');
        text.Append("  a_step_height ").Append(F((float)Member(c.Rec, "StepHeight"))).Append('\n');
        text.Append("  a_push_strength ").Append(F((float)Member(c.Rec, "PushStrength"))).Append('\n');
        text.Append("  a_jump_speed ").Append(F((float)Member(c.Rec, "JumpSpeed"))).Append('\n');
        text.Append("  a_wants_contact_events ")
            .Append(AvatarCapture.Bit((bool)Member(c.Rec, "WantsContactEvents"))).Append('\n');
        text.Append("  a_user_data ").Append(PositionProbeUserData.ToString(CultureInfo.InvariantCulture)).Append('\n');
    }

    /// <summary>The actor case's record/controller view, so `AppendWriteState`
    /// reads the actor case's own character.</summary>
    static PositionCase WriteCaseOf(PositionActor a) =>
        new PositionCase(a.Backend, a.Id, a.Rec, a.Controller, a.Step, 0);

    /// <summary>The actor case's reflected backend step: the record's
    /// `StepCharacter` at the probe's dt, which is what gives the controller
    /// its real velocity before a write.</summary>
    static void RunActorStep(PositionActor c)
    {
        c.Step.Invoke(c.Backend, new object[] { c.Rec, PositionProbeDt });
    }

    /// <summary>The record's movement intent at the write (`DesiredVelocity`,
    /// what the actor's `PushMovement` last sent): the walk request times the
    /// config's walk factor for the two cases that set one, zero for the rest.
    /// The replay's heartbeat runs the same intent, so its post-write state —
    /// the asked velocity, the ground state — is the step the pin recorded and
    /// not a second derivation of the factor here.</summary>
    static void AppendDesired(StringBuilder text, PositionActor c)
    {
        Num.Vector3 desired = (Num.Vector3)Member(c.Rec, "DesiredVelocity");
        text.Append("  d0_desired ");
        AppendVecWords(text, desired);
        text.Append('\n');
    }

    static Num.Vector3 ToNum(Vector3 v) => new Num.Vector3(v.X, v.Y, v.Z);

    /// <summary>The actor's facing in the backend's terms: the pin's own
    /// conversion is `new SQuaternion(q.X, q.Y, q.Z, q.W)` (JoltCharacter.cs
    /// 275), component for component.</summary>
    static Num.Quaternion ToNum(Quaternion q) => new Num.Quaternion(q.X, q.Y, q.Z, q.W);

    static Vector3 ToOm(Num.Vector3 v) => new Vector3(v.X, v.Y, v.Z);

    /// <summary>`actor-set-finite`: the actor's `Position` setter over a
    /// character that has a real velocity. The guard passes, `_position` is
    /// stored, and the backend call carries the velocity: the record's lanes
    /// are the pre-write bits, the placed flag is set and the backend's
    /// rejection counter does not move.</summary>
    static void AppendActorSetFinite(StringBuilder text)
    {
        PositionActor c = NewPositionActorCase();
        try
        {
            Type actorType = c.Actor.GetType();
            text.Append("case actor-set-finite\n");
            AppendActorDesc(text, c);
            RunActorStep(c);
            AppendActorState(text, "a0", actorType, c.Actor, c);
            AppendDesired(text, c);
            Num.Vector3 to = new Num.Vector3(PositionProbeX, PositionProbeY, PositionProbeCreateZ + 1f);
            long before = c.Backend.GetCapacityStats().RejectedNonFinite;
            actorType.GetProperty("Position", BindingFlags.Instance | BindingFlags.Public)!
                .GetSetMethod()!
                .Invoke(c.Actor, new object[] { ToOm(to) });
            text.Append("  write_pos ");
            AppendVecWords(text, to);
            text.Append('\n');
            text.Append("  write_rot ");
            AppendQuatWords(text, PositionProbeIdentity);
            text.Append('\n');
            AppendActorState(text, "a1", actorType, c.Actor, c);
            AppendWriteState(text, WriteCaseOf(c));
            AppendRejected(text, "rejected_before", before);
            AppendRejected(text, "rejected_after", c.Backend.GetCapacityStats().RejectedNonFinite);
        }
        finally
        {
            c.Backend.Dispose();
        }
    }

    /// <summary>`actor-set-nan`: the actor's own guard. The NaN is refused at
    /// the setter (286): `_position` keeps the place it was, no backend call
    /// is made and the character keeps its falling state, and the backend's
    /// rejection counter does not move, because `NonFiniteGuard.Rejected`
    /// only logs (NonFiniteGuard.cs 68-74).</summary>
    static void AppendActorSetNan(StringBuilder text)
    {
        PositionActor c = NewPositionActorCase();
        try
        {
            Type actorType = c.Actor.GetType();
            text.Append("case actor-set-nan\n");
            AppendActorDesc(text, c);
            RunActorStep(c);
            AppendActorState(text, "a0", actorType, c.Actor, c);
            AppendDesired(text, c);
            Num.Vector3 to = new Num.Vector3(float.NaN, PositionProbeY, PositionProbeCreateZ);
            long before = c.Backend.GetCapacityStats().RejectedNonFinite;
            actorType.GetProperty("Position", BindingFlags.Instance | BindingFlags.Public)!
                .GetSetMethod()!
                .Invoke(c.Actor, new object[] { ToOm(to) });
            text.Append("  write_pos ");
            AppendVecWords(text, to);
            text.Append('\n');
            text.Append("  write_rot ");
            AppendQuatWords(text, PositionProbeIdentity);
            text.Append('\n');
            AppendActorState(text, "a1", actorType, c.Actor, c);
            AppendWriteState(text, WriteCaseOf(c));
            AppendRejected(text, "rejected_before", before);
            AppendRejected(text, "rejected_after", c.Backend.GetCapacityStats().RejectedNonFinite);
        }
        finally
        {
            c.Backend.Dispose();
        }
    }

    /// <summary>`actor-reground`: the actor's un-bury (298-307) over a walk
    /// request and a real controller velocity: both of the actor's velocity
    /// fields and the backend's three clear, the position stores as given and
    /// the placed flag is set.</summary>
    static void AppendActorReground(StringBuilder text)
    {
        PositionActor c = NewPositionActorCase();
        try
        {
            Type actorType = c.Actor.GetType();
            text.Append("case actor-reground\n");
            AppendActorDesc(text, c);
            actorType.GetProperty("TargetVelocity", BindingFlags.Instance | BindingFlags.Public)!
                .SetValue(c.Actor, ToOm(new Num.Vector3(PositionProbeWalk, 0f, 0f)));
            RunActorStep(c);
            AppendActorState(text, "a0", actorType, c.Actor, c);
            AppendDesired(text, c);
            Num.Vector3 to = new Num.Vector3(PositionProbeX, PositionProbeY, PositionProbeCreateZ);
            long before = c.Backend.GetCapacityStats().RejectedNonFinite;
            actorType.GetMethod("ReGround", BindingFlags.Instance | BindingFlags.NonPublic)!
                .Invoke(c.Actor, new object[] { ToOm(to) });
            text.Append("  write_pos ");
            AppendVecWords(text, to);
            text.Append('\n');
            AppendActorState(text, "a1", actorType, c.Actor, c);
            AppendWriteState(text, WriteCaseOf(c));
            AppendRejected(text, "rejected_before", before);
            AppendRejected(text, "rejected_after", c.Backend.GetCapacityStats().RejectedNonFinite);
        }
        finally
        {
            c.Backend.Dispose();
        }
    }

    /// <summary>`actor-reground-nan`: the case that tells the actor's lack of
    /// a guard from the backend's. `ReGround` stores the NaN in `_position`
    /// and clears its own two velocities (299-302: no `NonFiniteGuard.Ok`
    /// there), while the backend refuses the position and counts it (3821):
    /// the character keeps its pose and its falling velocity.</summary>
    static void AppendActorRegroundNan(StringBuilder text)
    {
        PositionActor c = NewPositionActorCase();
        try
        {
            Type actorType = c.Actor.GetType();
            text.Append("case actor-reground-nan\n");
            AppendActorDesc(text, c);
            RunActorStep(c);
            AppendActorState(text, "a0", actorType, c.Actor, c);
            AppendDesired(text, c);
            Num.Vector3 to = new Num.Vector3(float.NaN, PositionProbeY, PositionProbeCreateZ);
            long before = c.Backend.GetCapacityStats().RejectedNonFinite;
            actorType.GetMethod("ReGround", BindingFlags.Instance | BindingFlags.NonPublic)!
                .Invoke(c.Actor, new object[] { ToOm(to) });
            text.Append("  write_pos ");
            AppendVecWords(text, to);
            text.Append('\n');
            AppendActorState(text, "a1", actorType, c.Actor, c);
            AppendWriteState(text, WriteCaseOf(c));
            AppendRejected(text, "rejected_before", before);
            AppendRejected(text, "rejected_after", c.Backend.GetCapacityStats().RejectedNonFinite);
        }
        finally
        {
            c.Backend.Dispose();
        }
    }

    /// <summary>`actor-placeback`: the carry-back (311-319). The drain runs
    /// first, so `_positionBeforeStep` is the creation centre and `_velocity`
    /// is a real two metres a second down, then the support it stood on is set
    /// back half a metre east and a quarter up: the actor goes to
    /// `objectNow + (positionBeforeStep - objectBefore)` in that exact
    /// association, `_velocity` clears, the walking request stays, the
    /// backend's reground runs and the terse update is requested once — twice
    /// counted, the drain's and the carry-back's. The three positions are
    /// exact in binary floating point, so the association is not observable
    /// in these numbers — any support within a factor of two of the
    /// pre-step position subtracts exactly (Sterbenz) and both orderings
    /// round the same real sum once; the association is source fidelity, and
    /// the port carries the pin's own expression.</summary>
    static void AppendActorPlaceBack(StringBuilder text)
    {
        PositionActor c = NewPositionActorCase();
        try
        {
            Type actorType = c.Actor.GetType();
            text.Append("case actor-placeback\n");
            AppendActorDesc(text, c);
            actorType.GetProperty("TargetVelocity", BindingFlags.Instance | BindingFlags.Public)!
                .SetValue(c.Actor, ToOm(new Num.Vector3(PositionProbeWalk, 0f, 0f)));
            // The drain's synthetic state: where the last step left it and
            // the velocity it carried down.
            var drain = new CharacterState
            {
                Character = c.Id,
                UserData = PositionProbeUserData,
                Position = new Num.Vector3(PositionProbeX, PositionProbeY, PositionProbeCreateZ),
                LinearVelocity = new Num.Vector3(0f, 0f, PositionProbeDrainVz),
                GroundNormal = Num.Vector3.UnitZ,
                GroundBody = default,
                GroundIsTerrain = false,
                IsSupported = false,
                IsSliding = false,
            };
            actorType.GetMethod("ApplyCharacterState", BindingFlags.Instance | BindingFlags.NonPublic)!
                .Invoke(c.Actor, new object[] { drain });
            Num.Vector3 objectBefore = new Num.Vector3(PositionProbeX + 2f, PositionProbeY, 1f);
            Num.Vector3 objectNow = new Num.Vector3(PositionProbeX + 2.5f, PositionProbeY, 1.25f);
            AppendActorState(text, "a0", actorType, c.Actor, c);
            AppendDesired(text, c);
            long before = c.Backend.GetCapacityStats().RejectedNonFinite;
            actorType.GetMethod("PlaceBackOnGround", BindingFlags.Instance | BindingFlags.NonPublic)!
                .Invoke(c.Actor, new object[] { ToOm(objectBefore), ToOm(objectNow) });
            text.Append("  write_before ");
            AppendVecWords(text, objectBefore);
            text.Append('\n');
            text.Append("  write_now ");
            AppendVecWords(text, objectNow);
            text.Append('\n');
            AppendActorState(text, "a1", actorType, c.Actor, c);
            AppendWriteState(text, WriteCaseOf(c));
            AppendRejected(text, "rejected_before", before);
            AppendRejected(text, "rejected_after", c.Backend.GetCapacityStats().RejectedNonFinite);
        }
        finally
        {
            c.Backend.Dispose();
        }
    }
}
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
    static string CaptureAvatar(string scenarioName, float? buoyancy = null, float? modifier = null)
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
            new HarnessOptions { PhysicsRateHz = 0, AvatarSpeedModifier = modifier ?? 1f });
        ConfirmLoaded(native);
        capture.Finish(scenarioName, result);
        return capture.Text(scenarioName, result, native);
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
            Actor = run.Actor;
            Backend = Member(scene, "_backend") as IPhysicsBackend
                ?? throw new InvalidOperationException(scenarioName + " backend is missing");
            if (!HasCharacter(run.Actor))
            {
                // avatar-stand-up-inside adds its avatar mid-run, at 1 s, as
                // ScenePresence.StandUp places one with no clearance check;
                // the attach retries on a later heartbeat.
                Pending = (scenarioName, run);
                return;
            }
            object character = Member(run.Actor, "_character");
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
            // writer and `LooseObjectInStep` finds no dynamic body in a scene
            // with none. The stick-to-floor sweep takes the pin's own condition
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
}
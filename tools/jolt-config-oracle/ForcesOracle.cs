// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// Q393 (P3.3g): the native scene's forces and step listeners. Each case drives
// one JoltPhysicsBackend directly - Initialize, the platform box, the scenario
// box, ActivateBody, then Step heartbeats - so everything recorded is what the
// backend's force paths produced:
//   ApplyForce (JoltPhysicsBackend.cs 2800-2809) and ApplyImpulse
//   (2822-2831): the finite guard, the resolve-to-dynamic and Jolt's
//   AddForce/AddImpulse.
//   SetBodyRotationLocks (2490-2516) and the mass-property surgery behind it
//   (ApplyMassProperties 2440-2472, SetInertiaElement 2474-2488,
//   LockedInertiaScale 2433).
//   The step-provider mechanism (JoltPhysicsBackend.StepProviders.cs): the
//   attach (85-105), the provider drop and the listener lifecycle
//   (135-174), the dispatch (194-223) and the provider contract itself
//   (StepForceProvider.cs 28-108: StepInfo, StepBody, IStepForceProvider).
// The cases are the harness push-box scenario (Tests/JoltPhysicsHarness/
// Harness.cs 1318-1334): a 1 m physical box let fall 1 m onto level ground (it
// settles and sleeps); at t = 5 s it is pushed east with the push that gives
// it 2 m/s - plus the variants this row must tell apart:
//   impulse  - the harness push itself, through ApplyImpulse: the velocity
//            changes at once and the solver carries the box east.
//   force    - the same push through ApplyForce, in the form
//            JoltPrim.AddForce (2185-2192) uses: force / LastTimeStep. Jolt
//            applies an accumulated force in every collision step of the next
//            Update, so the velocity ramps within the beat instead of jumping.
//   locks    - the box is created with a spin about Y and at beat 3, still in
//            the air, has all three rotation axes locked: the angular velocity
//            is zeroed (2513-2514), the locked axes' inertia rows and columns
//            are replaced (2451-2464) and the inverse diagonal is cut (2466-
//            2471). The box falls, lands on an edge and is pushed without
//            ever turning.
//   listener - the box settles and sleeps by beat 46, as the impulse case
//            shows. Two providers attach to the sleeping box at beat 50 (the
//            listener registers, but the box is inactive, so neither provider
//            is called), an impulse wakes it at beat 52 (both providers run
//            before every collision step while it is awake), and both detach
//            at beat 58, the box still awake (the last detach takes the
//            listener off, and the calls stop with it). Provider A adds
//            0.05 m/s east per call; provider B reads the X velocity and
//            halves it above 0.5 m/s or adds 0.02 m/s, so the two providers'
//            order is observable in the bits.
// The settings are the shipped [Jolt] values the Rust region scene carries,
// the same ones the scene-contacts recording names; the oracle sets them
// explicitly on every case and writes the header from the same values, so
// every header line describes the run that produced it. The inputs and every
// recorded field are float bits; two reads must match, and the native is the
// deterministic linux-x64 anchor or the run skips.

using System.Globalization;
using System.Numerics;
using System.Text;
using OpenSim.Region.PhysicsModules.Jolt.Backend;

namespace Ferroan.JoltConfigOracle;

static partial class RecordOracle
{
    const int PushBoxBeats = 65;
    const int PushBoxListenerBeats = 75;
    const float PushBoxHeartbeat = 1f / 11f;
    // The harness push-box releases at t = 5 s: beat 55 at the 1/11 heartbeat.
    const int PushBoxPushBeat = 55;
    const int PushBoxLockBeat = 3;
    // The box sleeps by beat 46 (the impulse case shows it); the attach waits
    // until it is asleep, the wake leaves two beats of margin and the detach
    // leaves the box awake, so the listener's removal is observable.
    const int PushBoxListenerAttachBeat = 50;
    const int PushBoxListenerDetachBeat = 58;
    // Provider A: adds this much east velocity per call.
    const float BoostDelta = 0.05f;
    // Provider B: above this X velocity it removes half, otherwise it adds this.
    const float HalveThreshold = 0.5f;
    const float HalveFactor = 0.5f;
    const float HalveAdd = 0.02f;
    // The solver inputs the header names and every case runs under: set
    // explicitly on the settings so the header describes the run and not the
    // pin's defaults. MinVelocityForRestitution is not a setting but the
    // backend's own constant (JoltPhysicsBackend.cs 723), which nothing reads
    // back, so the header names it as a literal.
    const float PushBoxGravityZ = -9.80665f;
    const int PushBoxPositionIterations = 2;
    const int PushBoxVelocityIterations = 20;
    const int PushBoxCollisionSteps = 6;
    const float PushBoxSpeculativeContactDistance = 0.02f;
    const float PushBoxSleepVelocityThreshold = 0.03f;
    const float BackendMinVelocityForRestitution = 1.0f;

    internal static string PushBoxText()
    {
        string first = CapturePushBox();
        string second = CapturePushBox();
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("push box differed between two reads");
        return first;
    }

    static string CapturePushBox()
    {
        NativeIdentity native = RequireAnchor();
        var text = new StringBuilder();
        text.Append("format 1\n");
        text.Append("channel backend\n");
        text.Append("scenario push-box\n");
        text.Append("baseline ").Append(Baseline).Append('\n');
        text.Append("source JoltPhysicsBackend.cs 2800-2809\n");
        text.Append("source_impulse JoltPhysicsBackend.cs 2822-2831\n");
        text.Append("source_locks JoltPhysicsBackend.cs 2490-2516\n");
        text.Append("source_mass_props JoltPhysicsBackend.cs 2440-2488\n");
        text.Append("source_locked_scale JoltPhysicsBackend.cs 2433\n");
        text.Append("source_provider JoltPhysicsBackend.StepProviders.cs 85-105\n");
        text.Append("source_provider_lifecycle JoltPhysicsBackend.StepProviders.cs 135-174\n");
        text.Append("source_provider_dispatch JoltPhysicsBackend.StepProviders.cs 194-223\n");
        text.Append("source_provider_api StepForceProvider.cs 28-108\n");
        text.Append("native_file ").Append(native.File).Append('\n');
        text.Append("native_size ").Append(native.Bytes.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("native_sha256 ").Append(native.Sha256).Append('\n');
        text.Append("native_rid ").Append(native.Rid).Append('\n');
        text.Append("native_origin ").Append(native.Origin).Append('\n');
        text.Append("heartbeat ").Append(F(PushBoxHeartbeat)).Append('\n');
        text.Append("collision_steps ").Append(PushBoxCollisionSteps.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("gravity_z ").Append(F(PushBoxGravityZ)).Append('\n');
        text.Append("velocity_iterations ").Append(PushBoxVelocityIterations.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("position_iterations ").Append(PushBoxPositionIterations.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("speculative_contact ").Append(F(PushBoxSpeculativeContactDistance)).Append('\n');
        text.Append("sleep_velocity ").Append(F(PushBoxSleepVelocityThreshold)).Append('\n');
        text.Append("min_velocity_for_restitution ").Append(F(BackendMinVelocityForRestitution)).Append('\n');
        // The platform every case shares: the static wood box the contacts
        // recording rests on, 3 x 3 x 0.5 m with its top at 28 m.
        text.Append("platform_half ").Append(F(1.5f)).Append(' ').Append(F(1.5f)).Append(' ').Append(F(0.25f)).Append('\n');
        text.Append("platform_pos ").Append(F(128f)).Append(' ').Append(F(128f)).Append(' ').Append(F(27.75f)).Append('\n');
        AppendPushCase(text, "impulse", Vector3.Zero, -1, 0, "impulse", PushBoxPushBeat, -1, -1, PushBoxBeats);
        AppendPushCase(text, "force", Vector3.Zero, -1, 0, "force", PushBoxPushBeat, -1, -1, PushBoxBeats);
        AppendPushCase(text, "locks", new Vector3(0f, 3f, 0f), PushBoxLockBeat, 7, "impulse", PushBoxPushBeat, -1, -1, PushBoxBeats);
        AppendPushCase(
            text,
            "listener",
            Vector3.Zero,
            -1,
            0,
            "impulse",
            PushBoxListenerAttachBeat + 2,
            PushBoxListenerAttachBeat,
            PushBoxListenerDetachBeat,
            PushBoxListenerBeats);
        ConfirmLoaded(native);
        return text.ToString().Replace("\r\n", "\n");
    }

    /// The settings every push-box case runs under: the pin's defaults with
    /// the header's own values set explicitly, so the header and the run
    /// cannot drift apart and a change to the defaults cannot leave the header
    /// naming a run the oracle did not run.
    static PhysicsBackendSettings PushBoxSettings()
    {
        var settings = PhysicsBackendSettings.Default;
        settings.Gravity = new Vector3(0f, 0f, PushBoxGravityZ);
        settings.PositionIterations = PushBoxPositionIterations;
        settings.VelocityIterations = PushBoxVelocityIterations;
        settings.CollisionSteps = PushBoxCollisionSteps;
        settings.SpeculativeContactDistance = PushBoxSpeculativeContactDistance;
        settings.SleepVelocityThreshold = PushBoxSleepVelocityThreshold;
        return settings;
    }

    static void AppendPushCase(
        StringBuilder text,
        string name,
        Vector3 angular,
        int lockBeat,
        int lockAxes,
        string pushKind,
        int pushBeat,
        int attachBeat,
        int detachBeat,
        int beats)
    {
        var settings = PushBoxSettings();
        var backend = new JoltPhysicsBackend();
        IDisposable attachBoost = null;
        IDisposable attachHalve = null;
        BoostStepProvider boost = null;
        HalveStepProvider halve = null;
        try
        {
            backend.Initialize(settings);
            ShapeId platformShape = backend.CreateBoxShape(new Vector3(1.5f, 1.5f, 0.25f));
            BodyDesc platformDesc = BodyDesc.Default;
            platformDesc.Shape = platformShape;
            platformDesc.Position = new Vector3(128f, 128f, 27.75f);
            platformDesc.Friction = 0.6f;
            platformDesc.Restitution = 0.5f;
            BodyId platform = backend.CreateBody(platformDesc);
            if (!platform.IsValid)
                throw new InvalidOperationException(name + " platform was refused");

            ShapeId boxShape = backend.CreateBoxShape(new Vector3(0.5f, 0.5f, 0.5f));
            BodyDesc boxDesc = BodyDesc.Default;
            boxDesc.Shape = boxShape;
            boxDesc.Position = new Vector3(128f, 128f, 29.5f);
            boxDesc.Orientation = Quaternion.Identity;
            boxDesc.LinearVelocity = Vector3.Zero;
            boxDesc.AngularVelocity = angular;
            boxDesc.MotionType = BodyMotionType.Dynamic;
            boxDesc.Layer = PhysicsLayer.Dynamic;
            boxDesc.Friction = 0.6f;
            boxDesc.Restitution = 0.5f;
            boxDesc.LinearDamping = 0.02f;
            boxDesc.AngularDamping = 0.05f;
            boxDesc.GravityFactor = 1f;
            boxDesc.Mass = 0f;
            boxDesc.Density = 10f;
            boxDesc.Ccd = ContinuousCollision.WhenFast;
            boxDesc.StartActive = false;
            boxDesc.WantsContactEvents = false;
            BodyId box = backend.CreateBody(boxDesc);
            if (!box.IsValid)
                throw new InvalidOperationException(name + " box was refused");

            // The pending-activation drain at the top of the next Simulate:
            // the box wakes before the first step, never on insert.
            backend.ActivateBody(box);
            float mass = backend.GetBodyMass(box);
            if (!(mass > 0f))
                throw new InvalidOperationException(name + " box has no mass");

            // The push the harness gives: the impulse that moves the mass at
            // 2 m/s. The force form is that impulse divided by the step
            // length, the form JoltPrim.AddForce (2185-2192) applies.
            Vector3 push = pushKind == "force"
                ? new Vector3(2f * mass / PushBoxHeartbeat, 0f, 0f)
                : new Vector3(2f * mass, 0f, 0f);

            text.Append("case ").Append(name).Append('\n');
            text.Append("box_half ").Append(F(0.5f)).Append(' ').Append(F(0.5f)).Append(' ').Append(F(0.5f)).Append('\n');
            text.Append("box_pos ").Append(F(128f)).Append(' ').Append(F(128f)).Append(' ').Append(F(29.5f)).Append('\n');
            text.Append("box_rot 00000000 00000000 00000000 3F800000\n");
            text.Append("box_lin 00000000 00000000 00000000\n");
            text.Append("box_ang ").Append(F(angular.X)).Append(' ').Append(F(angular.Y)).Append(' ').Append(F(angular.Z)).Append('\n');
            text.Append("mass ").Append(F(mass)).Append('\n');
            text.Append("beats ").Append(beats.ToString(CultureInfo.InvariantCulture)).Append('\n');
            text.Append("push_beat ").Append(pushBeat.ToString(CultureInfo.InvariantCulture)).Append('\n');
            text.Append("push_kind ").Append(pushKind).Append('\n');
            text.Append("push_vec ").Append(F(push.X)).Append(' ').Append(F(push.Y)).Append(' ').Append(F(push.Z)).Append('\n');
            if (lockBeat >= 0)
            {
                text.Append("lock_beat ").Append(lockBeat.ToString(CultureInfo.InvariantCulture)).Append('\n');
                text.Append("lock_axes ").Append(lockAxes.ToString(CultureInfo.InvariantCulture)).Append('\n');
            }
            if (attachBeat >= 0)
            {
                text.Append("attach_beat ").Append(attachBeat.ToString(CultureInfo.InvariantCulture)).Append('\n');
                text.Append("detach_beat ").Append(detachBeat.ToString(CultureInfo.InvariantCulture)).Append('\n');
                text.Append("boost ").Append(F(BoostDelta)).Append('\n');
                text.Append("halve_threshold ").Append(F(HalveThreshold)).Append('\n');
                text.Append("halve_factor ").Append(F(HalveFactor)).Append('\n');
                text.Append("halve_add ").Append(F(HalveAdd)).Append('\n');
            }

            var bodyBuf = new BodyState[64];
            var charBuf = new CharacterState[8];
            var contactBuf = new ContactReport[64];
            long lastBoost = 0;
            long lastHalve = 0;
            for (int beat = 0; beat < beats; beat++)
            {
                if (beat == attachBeat)
                {
                    boost = new BoostStepProvider();
                    halve = new HalveStepProvider();
                    attachBoost = backend.AttachStepForceProvider(box, boost);
                    attachHalve = backend.AttachStepForceProvider(box, halve);
                }
                if (beat == lockBeat)
                    backend.SetBodyRotationLocks(box, (lockAxes & 1) != 0, (lockAxes & 2) != 0, (lockAxes & 4) != 0);
                if (beat == pushBeat)
                {
                    if (pushKind == "force")
                        backend.ApplyForce(box, push);
                    else
                        backend.ApplyImpulse(box, push);
                }
                if (beat == detachBeat)
                {
                    // The halve attachment goes first: the boost stays attached
                    // until the last provider leaves, as the C# attachment
                    // disposes in any order and the listener drops with the
                    // last one.
                    attachHalve.Dispose();
                    attachHalve = null;
                    attachBoost.Dispose();
                    attachBoost = null;
                }
                StepResult result = backend.Step(PushBoxHeartbeat, bodyBuf, charBuf, contactBuf);
                if (result.BodyBufferOverflowed || result.ContactBufferOverflowed)
                    throw new InvalidOperationException(name + " beat " + beat.ToString(CultureInfo.InvariantCulture) + " overflowed a buffer");
                if (!backend.TryGetBodyState(box, out BodyState state))
                    throw new InvalidOperationException(name + " beat " + beat.ToString(CultureInfo.InvariantCulture) + " lost the box");
                var line = new StringBuilder();
                line.Append("beat ").Append(beat.ToString(CultureInfo.InvariantCulture));
                line.Append(" px=").Append(F(state.Position.X));
                line.Append(" py=").Append(F(state.Position.Y));
                line.Append(" pz=").Append(F(state.Position.Z));
                line.Append(" vx=").Append(F(state.LinearVelocity.X));
                line.Append(" vy=").Append(F(state.LinearVelocity.Y));
                line.Append(" vz=").Append(F(state.LinearVelocity.Z));
                line.Append(" wx=").Append(F(state.AngularVelocity.X));
                line.Append(" wy=").Append(F(state.AngularVelocity.Y));
                line.Append(" wz=").Append(F(state.AngularVelocity.Z));
                line.Append(" qx=").Append(F(state.Orientation.X));
                line.Append(" qy=").Append(F(state.Orientation.Y));
                line.Append(" qz=").Append(F(state.Orientation.Z));
                line.Append(" qw=").Append(F(state.Orientation.W));
                line.Append(" awake=").Append(backend.IsBodyAwake(box) ? "1" : "0");
                if (boost != null)
                {
                    line.Append(" calls_a=").Append((boost.Calls - lastBoost).ToString(CultureInfo.InvariantCulture));
                    line.Append(" calls_b=").Append((halve.Calls - lastHalve).ToString(CultureInfo.InvariantCulture));
                    lastBoost = boost.Calls;
                    lastHalve = halve.Calls;
                }
                text.Append(line).Append('\n');
            }
        }
        finally
        {
            attachHalve?.Dispose();
            attachBoost?.Dispose();
            backend.Dispose();
        }
    }

    /// Provider A: adds [`BoostDelta`] m/s east per call and counts the calls.
    sealed class BoostStepProvider : IStepForceProvider
    {
        public long Calls;

        public void OnStep(in StepBody body, in StepInfo step)
        {
            Calls++;
            body.AddLinearVelocity(new Vector3(BoostDelta, 0f, 0f));
        }
    }

    /// Provider B: reads the X velocity and removes half of it above
    /// [`HalveThreshold`], or adds [`HalveAdd`]. Applied after provider A this
    /// reads what A wrote, so the two providers' order shows in the bits.
    sealed class HalveStepProvider : IStepForceProvider
    {
        public long Calls;

        public void OnStep(in StepBody body, in StepInfo step)
        {
            Calls++;
            float vx = body.LinearVelocity.X;
            body.AddLinearVelocity(new Vector3(vx > HalveThreshold ? -HalveFactor * vx : HalveAdd, 0f, 0f));
        }
    }
}
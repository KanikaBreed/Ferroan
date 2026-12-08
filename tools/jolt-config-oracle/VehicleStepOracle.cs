// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// Records the IVehicleBody replay the vehicle chain closes on (Q160 / P3.20a):
// the VehicleStepSplitTests sequences run against the pinned VehicleController
// on a body with no engine, plus the whole-step fallback (JoltPrim.StepVehicleInEngine's
// `_vehicle.Step(timeStep)` when no provider is attached). Every ordered read and
// write the controller makes to the body is recorded, per collision step, with the
// state the body takes after each advance. The clock is injected (t0 = 2000-01-01
// UTC), so a stepped case is reproducible.
//
// Sources followed (OpenSim-Tranquillity at the Jolt pin, REFERENCES.md):
//   VehicleStepSplitTests.cs 24-156   the seven test methods and their sequences
//   VehicleBehaviourRig.cs 19-137     the body and rig the tests run on
//   IVehicleBody.cs 42-100            the interface the controller reads and writes
//   VehicleStepProvider.cs 30-160     the per-collision-step provider (the provider path)
//   JoltPrim.cs 2663-2678             the whole-step fallback
//   VehicleController.cs 1-65         the seam the port cites; Step/BeginUpdate/StepOnce,
//                                     the torque accumulator and CheckResetMotors
//   VehicleController.cs 822-874      RestoreFlags and RestoreFlagsOverPreset, the saved
//                                     vehicle's flag words (the row that calls them from
//                                     a host is P3.24b, JoltPrim.SetVehicle)
//   VehicleController.cs 906-1010     the motors across a region border: GetRunningMotors,
//                                     RestoreMotorDirections and RestoreRunningMotors
//   VehicleController.cs 1251-1343    Halcyon's cut of a spike the engine's contacts put
//                                     into the velocity (the gate stands at 1183-1186)
//   VehicleController.cs 1357-1520    the rest rule: IsIdle, HoldsAtRest, SteadySpeed,
//                                     Rest and Hold
//   VehicleController.cs 2032-2078    the boat ground drag and the sled's slope assist
//   VehicleController.cs 2138-2317    hover: the spring, UpOnlyCrossing, HoverFromAbove
//                                     and InWorldz's hover law
//   VehicleController.cs 2407-2543    the vertical attractor and the roll it owns
//   VehicleController.cs 2659-2756    banking
//   VehicleController.cs 2966-2977    the linear motor's offset turn
//   VehicleController.cs 3040-3115    InWorldz's motor-height rule: the down rays, the
//                                     measured height and the motors-off clock
//   VehicleController.cs 3122-3413    the angular motor and friction in both modes: the
//                                     documented step, InWorldz's halcyon motor and its
//                                     banking turn, and ChangeToWorld
//   VehicleController.cs 3438-3540    mouselook: MouselookMotor and SimulateMouselookInput
//   HalcyonVehicleLaws.cs 79-102 536-578 623-647
//                                     the motors-off-above-height rule, InWorldz's hover
//                                     law and BoatLeadingEdgeOnGround
//   VehicleSpring.cs 12-82            the damped spring the hover cases ride on
//
// The body here is a mirror of BehaviourBody (the pin's test double), with the
// access log added; Advance keeps the pin's System.Numerics axis-angle turn. The
// controller is the pinned one, called through its public BeginUpdate/StepOnce/Step
// and, for the torque case, its internal AddTorqueImpulse and private TorqueFini by
// reflection. No engine, no sensor sweep and no solver runs.
//
// Access-log line form (the Rust replay reproduces it byte for byte):
//   <seq> <Member> <r|w|c>[ <payload>]
// with seq a per-case decimal from zero, the member the C# interface names, r for a
// get, w for a set or SetGravityFactor, c for a void call, and the payload space
// separated 8-hex single-precision bits (a hit flag as 0/1). The state trace is one
// line per advance: the twelve rig State() floats as 8-hex bits.

using System.Globalization;
using System.Reflection;
using System.Security.Cryptography;
using System.Text;
using OpenMetaverse;
using OpenSim.Region.PhysicsModules.Jolt.Vehicles;

namespace Ferroan.JoltConfigOracle;

static class VehicleStepOracle
{
    const float Update = 1f / 45f;
    static readonly DateTime T0 = new(2000, 1, 1, 0, 0, 0, DateTimeKind.Utc);

    internal static string Capture()
    {
        if (!BitConverter.IsLittleEndian)
            throw new InvalidOperationException("the vehicle step digest is little-endian");
        string first = Build();
        string second = Build();
        if (first != second)
            throw new InvalidOperationException("vehicle step capture differed between two reads");
        return first;
    }

    static string Build()
    {
        var text = new StringBuilder();
        using var digest = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);

        text.Append("format 1\n");
        text.Append("byte_order little-endian\n");
        text.Append("source VehicleController.cs 1-65 184 307 312 328 375-382 388-391 462-505 822-874 906-1010 1018-1249 1251-1343 1357-1520 1640-1670 1817-1875 2032-2078 2138-2317 2407-2543 2659-2756 2966-2977 3040-3115 3122-3413 3438-3540\n");
        text.Append("source HalcyonVehicleLaws.cs 79-102 536-578 623-647\n");
        text.Append("source VehicleSpring.cs 12-82\n");
        text.Append("source VehicleStepProvider.cs 30-160\n");
        text.Append("source JoltPrim.cs 2663-2678\n");
        text.Append("source VehicleStepSplitTests.cs 24-156\n");
        text.Append("source VehicleBehaviourRig.cs 19-137\n");
        text.Append("source IVehicleBody.cs 42-100\n");
        text.Append("clock 2000-01-01T00:00:00Z\n");
        text.Append("ticks_per_second 10000000\n");
        text.Append("update ").Append(Fx(Update)).Append('\n');
        text.Append("simulated false\n");

        void Case(string name, string op, CaseLog log, string final, IEnumerable<string> shows)
        {
            string access = log.AccessSha;
            text.Append("case ").Append(name).Append('\n');
            text.Append("op ").Append(op).Append('\n');
            text.Append("access ").Append(access).Append('\n');
            if (log.State.Count > 0)
                text.Append("trace ").Append(log.StateSha).Append('\n');
            if (log.Engine.Count > 0)
                text.Append("engine ").Append(log.EngineSha).Append('\n');
            text.Append("final ").Append(final).Append('\n');
            foreach (string show in shows)
                text.Append("show ").Append(show).Append('\n');
            digest.AppendData(Encoding.UTF8.GetBytes(access));
            if (log.State.Count > 0)
                digest.AppendData(Encoding.UTF8.GetBytes(log.StateSha));
            if (log.Engine.Count > 0)
                digest.AppendData(Encoding.UTF8.GetBytes(log.EngineSha));
            digest.AppendData(Encoding.UTF8.GetBytes(final));
        }

        // ---- 1. A parameter set while the engine steps acts from the next Update ----
        foreach (int n in new[] { 1, 2, 4 })
        {
            var rig = new Rig(new VehicleSettings(), Vehicle.TYPE_CAR, gravity: false);
            rig.Body.LinearVelocity = new Vector3(10f, 0f, 0f);
            rig.Body.Log = true;
            rig.Car.BeginUpdate(Update);
            rig.Car.ProcessVectorVehicleParam(Vehicle.LINEAR_FRICTION_TIMESCALE, new Vector3(0.5f, 1000f, 1000f));
            for (int i = 0; i < n; i++)
            {
                rig.Car.StepOnce(Update / n, rig.Body);
                rig.Body.Advance(Update / n);
                rig.Body.RecordState();
            }
            float afterFirst = rig.Body.ViewLinearVelocity.X;
            rig.Car.BeginUpdate(Update);
            for (int i = 0; i < n; i++)
            {
                rig.Car.StepOnce(Update / n, rig.Body);
                rig.Body.Advance(Update / n);
                rig.Body.RecordState();
            }
            rig.Body.Log = false;
            Case(
                "param-during-update-n" + n.ToString(CultureInfo.InvariantCulture),
                "rig car documented secondlife gravity=false; body.LinearVelocity=(10,0,0); BeginUpdate(Update); LINEAR_FRICTION_TIMESCALE=(0.5,1000,1000); "
                    + n + "x{StepOnce(Update/" + n.ToString(CultureInfo.InvariantCulture) + ");Advance}; BeginUpdate(Update); "
                    + n + "x{StepOnce;Advance}; clock frozen at t0",
                rig.Body.Logs,
                Final12(rig.Body),
                new[] { "after_first_update_x " + Fx(afterFirst), "final_linear_x " + Fx(rig.Body.LinearVelocity.X) });
        }

        // ---- 2. A motor set waits for the next Update when the host asks it to ----
        {
            var rig = new Rig(new VehicleSettings(), Vehicle.TYPE_CAR, gravity: false);
            rig.Car.DeferStateChanges = true;
            rig.Car.ProcessVectorVehicleParam(Vehicle.LINEAR_MOTOR_DIRECTION, new Vector3(8f, 0f, 0f));
            rig.Body.Log = true;
            rig.Car.BeginUpdate(Update);
            rig.Car.StepOnce(Update, rig.Body);
            rig.Body.Log = false;
            // The host with no collision steps: the setting acts at once.
            var plain = new Rig(new VehicleSettings(), Vehicle.TYPE_CAR, gravity: false);
            plain.Car.ProcessVectorVehicleParam(Vehicle.LINEAR_MOTOR_DIRECTION, new Vector3(8f, 0f, 0f));
            Case(
                "motor-waits-for-next-update",
                "rig car documented secondlife gravity=false; DeferStateChanges=true; LINEAR_MOTOR_DIRECTION=(8,0,0); BeginUpdate(Update); StepOnce(Update); "
                    + "plain rig (no defer) LINEAR_MOTOR_DIRECTION=(8,0,0) acts at once",
                rig.Body.Logs,
                Final12(rig.Body),
                new[]
                {
                    "deferred_linear_motor_set " + (rig.Car.LinearMotorSet ? "1" : "0"),
                    "linear_motor_age " + Fx(Internal(rig.Car, "LinearMotorAge")),
                    "plain_linear_motor_set " + (plain.Car.LinearMotorSet ? "1" : "0"),
                    "final_linear_x " + Fx(rig.Body.LinearVelocity.X),
                });
        }

        // ---- 3. A type change drops a motor set that was waiting ----
        {
            var rig = new Rig(new VehicleSettings(), Vehicle.TYPE_CAR, gravity: false);
            rig.Car.DeferStateChanges = true;
            rig.Car.ProcessVectorVehicleParam(Vehicle.LINEAR_MOTOR_DIRECTION, new Vector3(8f, 0f, 0f));
            rig.Car.ProcessTypeChange(Vehicle.TYPE_SLED);
            rig.Body.Log = true;
            rig.Car.BeginUpdate(Update);
            rig.Body.Log = false;
            Case(
                "type-change-drops-waiting-motor",
                "rig car documented secondlife gravity=false; DeferStateChanges=true; LINEAR_MOTOR_DIRECTION=(8,0,0); ProcessTypeChange(TYPE_SLED); BeginUpdate(Update)",
                rig.Body.Logs,
                Final12(rig.Body),
                new[] { "linear_motor_set " + (rig.Car.LinearMotorSet ? "1" : "0"), "type " + ((int)rig.Car.Type).ToString(CultureInfo.InvariantCulture) });
        }

        // ---- 4. The wind is sampled in every collision step ----
        foreach (int n in new[] { 1, 2, 3 })
        {
            var rig = WindRig();
            rig.Body.Log = true;
            for (int i = 0; i < 16; i++)
                rig.StepUpdate(Update, n);
            rig.Body.Log = false;
            Case(
                "wind-sampled-n" + n.ToString(CultureInfo.InvariantCulture),
                "wind rig inworldz car; 16x StepUpdate(Update," + n.ToString(CultureInfo.InvariantCulture) + ")",
                rig.Body.Logs,
                Final12(rig.Body),
                new[] { "wind_reads " + rig.Body.WindReads.ToString(CultureInfo.InvariantCulture), "final_linear_x " + Fx(rig.Body.LinearVelocity.X) });
        }

        // ---- 5. A steady wind pushes the vehicle from the first step ----
        foreach (int n in new[] { 1, 3 })
        {
            var rig = WindRig();
            rig.Body.Log = true;
            for (int i = 0; i < 45; i++)
                rig.StepUpdate(Update, n);
            rig.Body.Log = false;
            Case(
                "steady-wind-n" + n.ToString(CultureInfo.InvariantCulture),
                "wind rig inworldz car; 45x StepUpdate(Update," + n.ToString(CultureInfo.InvariantCulture) + ")",
                rig.Body.Logs,
                Final12(rig.Body),
                new[] { "wind_reads " + rig.Body.WindReads.ToString(CultureInfo.InvariantCulture), "final_linear_x " + Fx(rig.Body.LinearVelocity.X) });
        }

        // ---- 6. A torque is handed to the body as the change of angular velocity ----
        foreach (int n in new[] { 1, 2, 4 })
        {
            var body = new CountingBody();
            var car = new VehicleController(body);
            car.ProcessTypeChange(Vehicle.TYPE_CAR);
            float sub = Update / n;
            body.Log = true;
            car.BeginUpdate(Update);
            car.StepOnce(sub, body);
            body.Log = false;
            body.AngularVelocity = Vector3.Zero;
            body.Log = true;
            // AddTorqueImpulse is internal and TorqueFini private; this assembly is not on
            // the pin's InternalsVisibleTo list, so both go through reflection.
            typeof(VehicleController).GetMethod("AddTorqueImpulse", BindingFlags.NonPublic | BindingFlags.Instance)!
                .Invoke(car, new object[] { new Vector3(0f, 0f, 5f) });
            typeof(VehicleController).GetMethod("TorqueFini", BindingFlags.NonPublic | BindingFlags.Instance)!
                .Invoke(car, null);
            body.Log = false;
            Case(
                "torque-as-av-change-n" + n.ToString(CultureInfo.InvariantCulture),
                "counting body (gravity zero, inertia (200,400,500)); TYPE_CAR; BeginUpdate(Update); StepOnce(Update/"
                    + n.ToString(CultureInfo.InvariantCulture) + "); AngularVelocity=zero; AddTorqueImpulse((0,0,5)); TorqueFini (reflection)",
                body.Logs,
                Final12(body),
                new[]
                {
                    "angular_velocity_z " + Fx(body.AngularVelocity.Z),
                    "torque_calls " + body.TorqueCalls.ToString(CultureInfo.InvariantCulture),
                    "force_calls " + body.ForceCalls.ToString(CultureInfo.InvariantCulture),
                });
        }

        // ---- 7. InWorldz attractor damping takes the same share in any number of steps ----
        foreach (int n in new[] { 2, 3, 4 })
        {
            var rig = AfterOneUpdateRig(n);
            rig.Body.Log = true;
            rig.StepUpdate(Update, n);
            rig.Body.Log = false;
            Case(
                "attractor-damping-n" + n.ToString(CultureInfo.InvariantCulture),
                "inworldz rig car gravity=false; VERTICAL_ATTRACTION_TIMESCALE=490; VERTICAL_ATTRACTION_EFFICIENCY=0.5; Tilt(5,0); "
                    + "AngularVelocity=UnitX*Orientation*0.5; StepUpdate(Update," + n.ToString(CultureInfo.InvariantCulture) + ")",
                rig.Body.Logs,
                Final12(rig.Body),
                new[] { "final_angular_length " + Fx(rig.Body.AngularVelocity.Length()) });
        }

        // ---- The whole-step fallback: JoltPrim.StepVehicleInEngine's `_vehicle.Step(timeStep)` ----
        {
            var rig = WindRig();
            rig.Car.ProcessVectorVehicleParam(Vehicle.LINEAR_MOTOR_DIRECTION, new Vector3(6f, 0f, 0f));
            rig.Body.Log = true;
            for (int i = 0; i < 16; i++)
                rig.Step(Update);
            rig.Body.Log = false;
            Case(
                "whole-step-fallback",
                "wind rig inworldz car; LINEAR_MOTOR_DIRECTION=(6,0,0); 16x Step(Update) (BeginUpdate+StepOnce(Update) per frame, no split)",
                rig.Body.Logs,
                Final12(rig.Body),
                new[] { "wind_reads " + rig.Body.WindReads.ToString(CultureInfo.InvariantCulture), "final_linear_x " + Fx(rig.Body.LinearVelocity.X) });
        }

        // ---- 8. A saved vehicle's flag words: a whole replacement, or a merge over
        // the record's own preset (RestoreFlagsCore / RestoreFlagsOverPresetCore). The
        // host that calls these from a saved record is P3.24b (JoltPrim.SetVehicle).
        // The words are the script's numbers (VehicleConstants.VehicleFlag); the
        // controller maps them to the engine's (ExtendedVehicleFlags), and the show
        // is the engine word the pinned cores leave in _props.Flags. ----
        {
            var rig = WindRigUnflagged();
            rig.Car.RestoreFlags(0x20000);
            rig.Body.Log = true;
            for (int i = 0; i < 16; i++)
                rig.StepUpdate(Update, 1);
            rig.Body.Log = false;
            Case(
                "restore-flags-replace",
                "wind rig inworldz car without the wind flag; RestoreFlags(0x20000); 16x StepUpdate(Update,1)",
                rig.Body.Logs,
                Final12(rig.Body),
                new[]
                {
                    "flags " + FlagsOf(rig.Car).ToString("X8", CultureInfo.InvariantCulture),
                    "wind_reads " + rig.Body.WindReads.ToString(CultureInfo.InvariantCulture),
                    "final_linear_x " + Fx(rig.Body.LinearVelocity.X),
                });
        }
        {
            // The record's word differs from the record's own preset (0x40002:
            // LIMIT_MOTOR_DOWN | LIMIT_ROLL_ONLY) on LIMIT_ROLL_ONLY and on the wind
            // flag: those two take the record's values, every other flag keeps what
            // the controller holds. A plain set would drop the preset's other flags;
            // an OR would keep LIMIT_ROLL_ONLY the record refuses.
            var rig = WindRigUnflagged();
            rig.Car.RestoreFlagsOverPreset(0x20000, 0x40002);
            rig.Body.Log = true;
            for (int i = 0; i < 16; i++)
                rig.StepUpdate(Update, 1);
            rig.Body.Log = false;
            Case(
                "restore-flags-over-preset",
                "wind rig inworldz car without the wind flag; RestoreFlagsOverPreset(0x20000, 0x40002); 16x StepUpdate(Update,1)",
                rig.Body.Logs,
                Final12(rig.Body),
                new[]
                {
                    "flags " + FlagsOf(rig.Car).ToString("X8", CultureInfo.InvariantCulture),
                    "wind_reads " + rig.Body.WindReads.ToString(CultureInfo.InvariantCulture),
                    "final_linear_x " + Fx(rig.Body.LinearVelocity.X),
                });
        }

        // ---- 9. The Second Life hover spring: a car above its hover height falls
        // toward it under the spring and gravity (HOVER_UP_ONLY cleared, so the
        // spring may also push down). ----
        {
            var rig = new Rig(new VehicleSettings(), Vehicle.TYPE_CAR, gravity: true);
            rig.Car.ProcessVehicleFlags(32, true);   // HOVER_UP_ONLY off: the plain spring
            rig.Car.ProcessFloatVehicleParam(Vehicle.HOVER_TIMESCALE, 2f);
            rig.Car.ProcessFloatVehicleParam(Vehicle.HOVER_EFFICIENCY, 0.5f);
            rig.Car.ProcessFloatVehicleParam(Vehicle.HOVER_HEIGHT, 100f);
            rig.Body.Position = new Vector3(128f, 128f, 101f);   // a metre above the height
            rig.Body.Log = true;
            for (int i = 0; i < 16; i++)
                rig.StepUpdate(Update, 1);
            rig.Body.Log = false;
            Case(
                "hover-spring-sl",
                "rig car documented secondlife gravity=true; HOVER_UP_ONLY removed; HOVER_TIMESCALE=2; HOVER_EFFICIENCY=0.5; HOVER_HEIGHT=100; "
                    + "body z=101; 16x StepUpdate(Update,1)",
                rig.Body.Logs,
                Final12(rig.Body),
                new[]
                {
                    "final_z " + Fx(rig.Body.ViewPositionZ),
                    "final_linear_z " + Fx(rig.Body.ViewLinearVelocity.Z),
                });
        }

        // ---- 10. HOVER_UP_ONLY rising through the height inside a step: the spring
        // lets go where the vehicle passes its height (UpOnlyCrossing), and the
        // carried share is handed back when it stops acting above the height. ----
        {
            var rig = new Rig(new VehicleSettings(), Vehicle.TYPE_CAR, gravity: true);
            rig.Car.ProcessVehicleFlags(32, false);   // HOVER_UP_ONLY on (the car preset holds it)
            rig.Car.ProcessFloatVehicleParam(Vehicle.HOVER_TIMESCALE, 2f);
            rig.Car.ProcessFloatVehicleParam(Vehicle.HOVER_EFFICIENCY, 0.5f);
            rig.Car.ProcessFloatVehicleParam(Vehicle.HOVER_HEIGHT, 100f);
            rig.Body.Position = new Vector3(128f, 128f, 99.5f);   // half a metre below
            rig.Body.LinearVelocity = new Vector3(0f, 0f, 30f);   // rising through it inside the step
            rig.Body.Log = true;
            for (int i = 0; i < 4; i++)
                rig.StepUpdate(Update, 1);
            rig.Body.Log = false;
            Case(
                "hover-up-only-crossing",
                "rig car documented secondlife gravity=true; HOVER_UP_ONLY; HOVER_TIMESCALE=2; HOVER_EFFICIENCY=0.5; HOVER_HEIGHT=100; "
                    + "body z=99.5, linear=(0,0,30); 4x StepUpdate(Update,1)",
                rig.Body.Logs,
                Final12(rig.Body),
                new[]
                {
                    "final_z " + Fx(rig.Body.ViewPositionZ),
                    "final_linear_z " + Fx(rig.Body.ViewLinearVelocity.Z),
                });
        }

        // ---- 11. HOVER_UP_ONLY falling through the height inside a step: the
        // vehicle falls freely to the height, the spring acts from there, and the
        // gravity above the height (which buoyancy no longer cancels) goes with it
        // (HoverFromAbove). ----
        {
            var rig = new Rig(new VehicleSettings(), Vehicle.TYPE_CAR, gravity: true);
            rig.Car.ProcessVehicleFlags(32, false);   // HOVER_UP_ONLY on
            rig.Car.ProcessFloatVehicleParam(Vehicle.HOVER_TIMESCALE, 2f);
            rig.Car.ProcessFloatVehicleParam(Vehicle.HOVER_EFFICIENCY, 0.5f);
            rig.Car.ProcessFloatVehicleParam(Vehicle.HOVER_HEIGHT, 100f);
            rig.Body.Position = new Vector3(128f, 128f, 100.05f);   // just above the height
            rig.Body.LinearVelocity = new Vector3(0f, 0f, -3f);     // falling through it inside the step
            rig.Body.Log = true;
            for (int i = 0; i < 4; i++)
                rig.StepUpdate(Update, 1);
            rig.Body.Log = false;
            Case(
                "hover-from-above",
                "rig car documented secondlife gravity=true; HOVER_UP_ONLY; HOVER_TIMESCALE=2; HOVER_EFFICIENCY=0.5; HOVER_HEIGHT=100; "
                    + "body z=100.05, linear=(0,0,-3); 4x StepUpdate(Update,1)",
                rig.Body.Logs,
                Final12(rig.Body),
                new[]
                {
                    "final_z " + Fx(rig.Body.ViewPositionZ),
                    "final_linear_z " + Fx(rig.Body.ViewLinearVelocity.Z),
                });
        }

        // ---- 12. InWorldz's hover: Halcyon's force law over its 15 ms steps, and
        // no gravity while the hover acts. ----
        {
            var rig = new Rig(new VehicleSettings { Behaviour = VehicleBehaviour.InWorldz }, Vehicle.TYPE_CAR, gravity: true);
            rig.Car.ProcessFloatVehicleParam(Vehicle.HOVER_TIMESCALE, 0.5f);
            rig.Car.ProcessFloatVehicleParam(Vehicle.HOVER_EFFICIENCY, 0.5f);
            rig.Car.ProcessFloatVehicleParam(Vehicle.HOVER_HEIGHT, 101f);
            rig.Body.Position = new Vector3(128f, 128f, 100f);
            rig.Body.Log = true;
            for (int i = 0; i < 16; i++)
                rig.StepUpdate(Update, 1);
            rig.Body.Log = false;
            Case(
                "hover-inworldz",
                "rig car inworldz gravity=true; HOVER_TIMESCALE=0.5; HOVER_EFFICIENCY=0.5; HOVER_HEIGHT=101; body z=100; 16x StepUpdate(Update,1)",
                rig.Body.Logs,
                Final12(rig.Body),
                new[]
                {
                    "final_z " + Fx(rig.Body.ViewPositionZ),
                    "final_linear_z " + Fx(rig.Body.ViewLinearVelocity.Z),
                    "final_gravity_factor " + Fx(rig.Body.ViewGravityFactor),
                });
        }

        // ---- 13. The Second Life vertical attractor (the documented damped spring
        // on roll and pitch, LIMIT_ROLL_ONLY cleared) with banking on: the roll
        // gives the vehicle a yaw rate, and the roll rate the attractor owns turns
        // with the vehicle from the second step. ----
        {
            var rig = new Rig(new VehicleSettings(), Vehicle.TYPE_CAR, gravity: false);
            rig.Car.ProcessVehicleFlags(2, true);   // LIMIT_ROLL_ONLY off: the pitch spring acts
            rig.Car.ProcessFloatVehicleParam(Vehicle.VERTICAL_ATTRACTION_TIMESCALE, 2f);
            rig.Car.ProcessFloatVehicleParam(Vehicle.VERTICAL_ATTRACTION_EFFICIENCY, 0.5f);
            rig.Car.ProcessFloatVehicleParam(Vehicle.BANKING_EFFICIENCY, 0.5f);
            rig.Car.ProcessFloatVehicleParam(Vehicle.BANKING_MIX, 0f);
            rig.Tilt(15, 10);
            rig.Body.Log = true;
            for (int i = 0; i < 3; i++)
                rig.StepUpdate(Update, 1);
            rig.Body.Log = false;
            Case(
                "attractor-banking-sl",
                "rig car documented secondlife gravity=false; LIMIT_ROLL_ONLY removed; VERTICAL_ATTRACTION_TIMESCALE=2; VERTICAL_ATTRACTION_EFFICIENCY=0.5; "
                    + "BANKING_EFFICIENCY=0.5; BANKING_MIX=0; Tilt(15,10); 3x StepUpdate(Update,1)",
                rig.Body.Logs,
                Final12(rig.Body),
                new[]
                {
                    "final_angular_length " + Fx(rig.Body.ViewAngularVelocity.Length()),
                    "final_angular_z " + Fx(rig.Body.ViewAngularVelocity.Z),
                });
        }

        // ---- 14. Second Life's mouselook: with VEHICLE_FLAG_MOUSELOOK_STEER and
        // _BANK and the driver's camera, the angular motor aims at the camera
        // (MouselookMotor), each axis held to the script's direction. ----
        {
            var rig = new Rig(new VehicleSettings(), Vehicle.TYPE_CAR, gravity: false);
            rig.Car.ProcessVehicleFlags(128 | 256, false);   // MOUSELOOK_STEER | MOUSELOOK_BANK
            rig.Car.ProcessVectorVehicleParam(Vehicle.ANGULAR_MOTOR_DIRECTION, new Vector3(0.6f, 0.4f, 0.2f));
            rig.Car.DriverCamera = () => new DriverView(new Vector3(1f, 1f, -0.3f), true);
            rig.Body.Log = true;
            for (int i = 0; i < 8; i++)
                rig.StepUpdate(Update, 1);
            rig.Body.Log = false;
            Case(
                "mouselook-sl",
                "rig car documented secondlife gravity=false; MOUSELOOK_STEER|MOUSELOOK_BANK; ANGULAR_MOTOR_DIRECTION=(0.6,0.4,0.2); "
                    + "driver camera (1,1,-0.3) in mouselook; 8x StepUpdate(Update,1)",
                rig.Body.Logs,
                Final12(rig.Body),
                new[]
                {
                    "final_angular_length " + Fx(rig.Body.ViewAngularVelocity.Length()),
                    "final_angular_z " + Fx(rig.Body.ViewAngularVelocity.Z),
                });
        }

        // ---- 15. InWorldz's camera steering: MOUSEPOINT_STEER and _MOUSEPOINT_BANK
        // set the angular motor from the driver's camera shares in every Update
        // (SimulateMouselookInput); banking is the later set and stands. ----
        {
            var rig = new Rig(new VehicleSettings { Behaviour = VehicleBehaviour.InWorldz }, Vehicle.TYPE_CAR, gravity: false);
            rig.Car.ProcessVehicleFlags(0x100000 | 0x200000, false);   // MOUSEPOINT_STEER | MOUSEPOINT_BANK
            rig.Car.ProcessVectorVehicleParam(Vehicle.ANGULAR_MOTOR_DIRECTION, new Vector3(0.5f, 0.5f, 0.5f));
            rig.Car.DriverCamera = () => new DriverView(new Vector3(1f, 0.4f, -0.2f), false);
            rig.Body.Log = true;
            for (int i = 0; i < 8; i++)
                rig.StepUpdate(Update, 1);
            rig.Body.Log = false;
            Case(
                "mouselook-inworldz",
                "rig car inworldz gravity=false; MOUSEPOINT_STEER|MOUSEPOINT_BANK; ANGULAR_MOTOR_DIRECTION=(0.5,0.5,0.5); "
                    + "driver camera (1,0.4,-0.2) not in mouselook; 8x StepUpdate(Update,1)",
                rig.Body.Logs,
                Final12(rig.Body),
                new[]
                {
                    "final_angular_length " + Fx(rig.Body.ViewAngularVelocity.Length()),
                    "final_angular_z " + Fx(rig.Body.ViewAngularVelocity.Z),
                });
        }

        // ---- 16. The rest rule: a car resting on the ground is idle and held at
        // rest; one in the air is not held; one with its motor pulling is not idle.
        // Hold zeroes the velocities and keeps the gravity share on the body; Rest
        // only runs the motors' decay clocks on. ----
        {
            var ground = new Rig(new VehicleSettings(), Vehicle.TYPE_CAR, gravity: true);
            ground.Body.ContactMu = 0.8f;
            bool groundIdle = ground.Car.IsIdle;
            bool groundHolds = ground.Car.HoldsAtRest;

            var air = new Rig(new VehicleSettings(), Vehicle.TYPE_CAR, gravity: true);
            bool airHolds = air.Car.HoldsAtRest;

            var motor = new Rig(new VehicleSettings(), Vehicle.TYPE_CAR, gravity: false);
            motor.Car.ProcessVectorVehicleParam(Vehicle.LINEAR_MOTOR_DIRECTION, new Vector3(8f, 0f, 0f));
            motor.StepUpdate(Update, 1);
            bool motorIdle = motor.Car.IsIdle;
            motor.Body.Log = true;
            motor.Car.Hold(Update);
            motor.Car.GetRunningMotors(out MotorRunningState? afterHold, out _);
            motor.Car.Rest(Update);
            motor.Car.GetRunningMotors(out MotorRunningState? afterRest, out _);
            motor.Body.Log = false;
            Case(
                "rest-hold",
                "ground rig car documented secondlife gravity=true ContactMu=0.8: IsIdle, HoldsAtRest; air rig: HoldsAtRest; "
                    + "motor rig LINEAR_MOTOR_DIRECTION=(8,0,0), 1x StepUpdate: IsIdle, Hold(Update) (logged), Rest(Update); "
                    + "GetRunningMotors linear age after each",
                motor.Body.Logs,
                Final12(motor.Body),
                new[]
                {
                    "ground_is_idle " + (groundIdle ? "1" : "0"),
                    "ground_holds_at_rest " + (groundHolds ? "1" : "0"),
                    "air_holds_at_rest " + (airHolds ? "1" : "0"),
                    "motor_is_idle " + (motorIdle ? "1" : "0"),
                    "linear_age_after_hold " + Running(afterHold),
                    "linear_age_after_rest " + Running(afterRest),
                });
        }

        // ---- 17. VEHICLE_LINEAR_MOTOR_OFFSET: the motor's push at the offset also
        // turns the vehicle (MotorOffsetTurn: dw = I^-1 (r x m dv)). ----
        {
            var rig = new Rig(new VehicleSettings(), Vehicle.TYPE_CAR, gravity: false);
            rig.Car.ProcessVectorVehicleParam(Vehicle.LINEAR_MOTOR_OFFSET, new Vector3(0f, 0.5f, 0f));
            rig.Car.ProcessVectorVehicleParam(Vehicle.LINEAR_MOTOR_DIRECTION, new Vector3(8f, 0f, 0f));
            rig.Body.Log = true;
            for (int i = 0; i < 4; i++)
                rig.StepUpdate(Update, 1);
            rig.Body.Log = false;
            Case(
                "motor-offset-turn",
                "rig car documented secondlife gravity=false; LINEAR_MOTOR_OFFSET=(0,0.5,0); LINEAR_MOTOR_DIRECTION=(8,0,0); 4x StepUpdate(Update,1)",
                rig.Body.Logs,
                Final12(rig.Body),
                new[]
                {
                    "final_linear_x " + Fx(rig.Body.ViewLinearVelocity.X),
                    "final_angular_z " + Fx(rig.Body.ViewAngularVelocity.Z),
                });
        }

        // ---- 18. The motors across a region border: GetRunningMotors takes the
        // running state (and a motor set under DeferStateChanges counts as set at
        // its start); RestoreMotorDirections holds the directions as settings;
        // RestoreRunningMotors takes a arrived vehicle up where its motors were. ----
        {
            var rig = new Rig(new VehicleSettings(), Vehicle.TYPE_CAR, gravity: false);
            rig.Car.ProcessVectorVehicleParam(Vehicle.LINEAR_MOTOR_DIRECTION, new Vector3(8f, 0f, 0f));
            rig.Car.ProcessVectorVehicleParam(Vehicle.ANGULAR_MOTOR_DIRECTION, new Vector3(0f, 0f, 0.5f));
            for (int i = 0; i < 3; i++)
                rig.StepUpdate(Update, 1);
            rig.Car.GetRunningMotors(out MotorRunningState? linear, out MotorRunningState? angular);

            // A motor set just before the call, not yet taken into the running state.
            var pending = new Rig(new VehicleSettings(), Vehicle.TYPE_CAR, gravity: false);
            pending.Car.DeferStateChanges = true;
            pending.Car.ProcessVectorVehicleParam(Vehicle.LINEAR_MOTOR_DIRECTION, new Vector3(4f, 0f, 0f));
            pending.Car.GetRunningMotors(out MotorRunningState? pendingLinear, out _);

            // The vehicle that arrived: the directions as settings, the motors where
            // they were, and the steps carry on from there.
            var arrived = new Rig(new VehicleSettings(), Vehicle.TYPE_CAR, gravity: false);
            arrived.Car.RestoreMotorDirections(new Vector3(8f, 0f, 0f), new Vector3(0f, 0f, 0.5f));
            arrived.Car.RestoreRunningMotors(linear, angular);
            arrived.Body.Log = true;
            for (int i = 0; i < 3; i++)
                arrived.StepUpdate(Update, 1);
            arrived.Body.Log = false;
            arrived.Car.GetRunningMotors(out MotorRunningState? arrivedLinear, out _);
            Case(
                "motors-across-border",
                "rig car documented secondlife gravity=false; LINEAR_MOTOR_DIRECTION=(8,0,0); ANGULAR_MOTOR_DIRECTION=(0,0,0.5); 3x StepUpdate; "
                    + "GetRunningMotors; pending rig DeferStateChanges LINEAR_MOTOR_DIRECTION=(4,0,0) GetRunningMotors; "
                    + "arrived rig RestoreMotorDirections((8,0,0),(0,0,0.5)) RestoreRunningMotors(state) 3x StepUpdate",
                arrived.Body.Logs,
                Final12(arrived.Body),
                new[]
                {
                    "running_linear " + Running(linear),
                    "running_angular " + Running(angular),
                    "pending_linear " + Running(pendingLinear),
                    "arrived_linear " + Running(arrivedLinear),
                    "arrived_final_linear_x " + Fx(arrived.Body.ViewLinearVelocity.X),
                    "arrived_final_angular_z " + Fx(arrived.Body.ViewAngularVelocity.Z),
                });
        }

        // ---- 19. InWorldz's boat ground drag: a boat with HOVER_WATER_ONLY whose
        // leading hull edge is at or under the terrain loses its linear motor
        // (its decay clock goes to MotorOffClock and its target to zero). ----
        {
            var rig = new Rig(new VehicleSettings { Behaviour = VehicleBehaviour.InWorldz }, Vehicle.TYPE_BOAT, gravity: false);
            rig.Body.BoundsHalfSize = new Vector3(1f, 2f, 0.5f);
            rig.Body.Position = new Vector3(128f, 128f, 0.2f);
            rig.Body.LinearVelocity = new Vector3(2f, 0f, 0f);
            rig.Car.ProcessVectorVehicleParam(Vehicle.LINEAR_MOTOR_DIRECTION, new Vector3(8f, 0f, 0f));
            rig.Body.Log = true;
            for (int i = 0; i < 2; i++)
                rig.StepUpdate(Update, 1);
            rig.Body.Log = false;
            rig.Car.GetRunningMotors(out MotorRunningState? linearAfter, out _);
            Case(
                "boat-ground-drag",
                "rig boat inworldz gravity=false (HOVER_WATER_ONLY from the preset); bounds half (1,2,0.5); body z=0.2, linear=(2,0,0); "
                    + "LINEAR_MOTOR_DIRECTION=(8,0,0); 2x StepUpdate(Update,1); GetRunningMotors linear",
                rig.Body.Logs,
                Final12(rig.Body),
                new[]
                {
                    "linear_after " + Running(linearAfter),
                    "final_linear_x " + Fx(rig.Body.ViewLinearVelocity.X),
                });
        }

        // ---- 20. The sled's slope assist: a sled pitched nose down accelerates
        // along its nose (SledAssist: k g sqrt(|sin pitch|)) through the linear
        // motor and friction equation. ----
        {
            var rig = new Rig(new VehicleSettings(), Vehicle.TYPE_SLED, gravity: true);
            rig.Tilt(0, 15);   // nose down
            rig.Body.Log = true;
            for (int i = 0; i < 16; i++)
                rig.StepUpdate(Update, 1);
            rig.Body.Log = false;
            Case(
                "sled-slope",
                "rig sled documented secondlife gravity=true; Tilt(0,15) nose down; 16x StepUpdate(Update,1)",
                rig.Body.Logs,
                Final12(rig.Body),
                new[]
                {
                    "final_linear_x " + Fx(rig.Body.ViewLinearVelocity.X),
                    "final_z " + Fx(rig.Body.ViewPositionZ),
                });
        }

        // ---- 21. InWorldz's motor-height rule, ray hit: a moving car with a box
        // and a floor 2.5 m below the left ray's start measures its height as the
        // ray distance less the vehicle's own metre (1.5), over the 1 m limit. The
        // rule's clock runs eight steps' time on every step, so the delay of 0.5 s
        // runs out on the third step above the limit and the linear motor is
        // switched off: the car can no longer be driven. ----
        {
            var rig = new Rig(new VehicleSettings { Behaviour = VehicleBehaviour.InWorldz }, Vehicle.TYPE_CAR, gravity: false);
            rig.Car.ProcessFloatVehicleParam(Vehicle.DISABLE_MOTORS_ABOVE, 1f);
            rig.Car.ProcessFloatVehicleParam(Vehicle.DISABLE_MOTORS_AFTER, 0.5f);
            rig.Body.BoundsHalfSize = new Vector3(1f, 2f, 0.5f);
            rig.Body.RayFloorZ = 0f;
            rig.Body.Position = new Vector3(128f, 128f, 2f);
            rig.Body.LinearVelocity = new Vector3(2f, 0f, 0f);
            rig.Car.ProcessVectorVehicleParam(Vehicle.LINEAR_MOTOR_DIRECTION, new Vector3(8f, 0f, 0f));
            rig.Body.Log = true;
            for (int i = 0; i < 10; i++)
                rig.StepUpdate(Update, 1);
            rig.Body.Log = false;
            Case(
                "motor-height-ray-hit",
                "rig car inworldz gravity=false; DISABLE_MOTORS_ABOVE=1, DISABLE_MOTORS_AFTER=0.5; bounds half (1,2,0.5); "
                    + "ray floor z=0; body z=2, linear=(2,0,0); LINEAR_MOTOR_DIRECTION=(8,0,0); 10x StepUpdate(Update,1)",
                rig.Body.Logs,
                Final12(rig.Body),
                new[]
                {
                    "rays_cast " + rig.Body.RaysCast.ToString(CultureInfo.InvariantCulture),
                    "height_above " + Fx(FieldHeightAbove(rig.Car)),
                    "motors_off " + (FieldMotorsOffByHeight(rig.Car) ? "1" : "0"),
                    "final_linear_x " + Fx(rig.Body.ViewLinearVelocity.X),
                });
        }

        // ---- 22. The same rule with both rays missing: the floor is 12.5 m below
        // the ray start, past three times the limit, so the height stands at the
        // limit-plus-one fallback, over the limit all the same, and the motors go
        // off on the same clock. ----
        {
            var rig = new Rig(new VehicleSettings { Behaviour = VehicleBehaviour.InWorldz }, Vehicle.TYPE_CAR, gravity: false);
            rig.Car.ProcessFloatVehicleParam(Vehicle.DISABLE_MOTORS_ABOVE, 1f);
            rig.Car.ProcessFloatVehicleParam(Vehicle.DISABLE_MOTORS_AFTER, 0.5f);
            rig.Body.BoundsHalfSize = new Vector3(1f, 2f, 0.5f);
            rig.Body.RayFloorZ = -10f;
            rig.Body.Position = new Vector3(128f, 128f, 2f);
            rig.Body.LinearVelocity = new Vector3(2f, 0f, 0f);
            rig.Car.ProcessVectorVehicleParam(Vehicle.LINEAR_MOTOR_DIRECTION, new Vector3(8f, 0f, 0f));
            rig.Body.Log = true;
            for (int i = 0; i < 10; i++)
                rig.StepUpdate(Update, 1);
            rig.Body.Log = false;
            Case(
                "motor-height-ray-miss",
                "rig car inworldz gravity=false; DISABLE_MOTORS_ABOVE=1, DISABLE_MOTORS_AFTER=0.5; bounds half (1,2,0.5); "
                    + "ray floor z=-10; body z=2, linear=(2,0,0); LINEAR_MOTOR_DIRECTION=(8,0,0); 10x StepUpdate(Update,1)",
                rig.Body.Logs,
                Final12(rig.Body),
                new[]
                {
                    "rays_cast " + rig.Body.RaysCast.ToString(CultureInfo.InvariantCulture),
                    "height_above " + Fx(FieldHeightAbove(rig.Car)),
                    "motors_off " + (FieldMotorsOffByHeight(rig.Car) ? "1" : "0"),
                    "final_linear_x " + Fx(rig.Body.ViewLinearVelocity.X),
                });
        }

        // ---- 23. Halcyon's spike cut: an InWorldz vehicle whose engine-side
        // velocity changes past both limits between two collision steps (60 m/s
        // upward over the 50, 120 rad/s of pitch over the 100) has the change cut
        // from its velocities in the next step, and the two counters say so. ----
        {
            var rig = new Rig(new VehicleSettings { Behaviour = VehicleBehaviour.InWorldz }, Vehicle.TYPE_CAR, gravity: false);
            rig.Body.Log = true;
            rig.StepUpdate(Update, 1);
            rig.Body.LinearVelocity = new Vector3(0f, 0f, 60f);
            rig.Body.AngularVelocity = new Vector3(0f, 120f, 0f);
            rig.StepUpdate(Update, 1);
            rig.Body.Log = false;
            Case(
                "physx-spike-cut",
                "rig car inworldz gravity=false; StepUpdate(Update,1); engine-side linear=(0,0,60), angular=(0,120,0); "
                    + "StepUpdate(Update,1)",
                rig.Body.Logs,
                Final12(rig.Body),
                new[]
                {
                    "spike_angular_cuts " + rig.Car.SpikeAngularCuts.ToString(CultureInfo.InvariantCulture),
                    "spike_linear_cuts " + rig.Car.SpikeLinearCuts.ToString(CultureInfo.InvariantCulture),
                    "final_linear_z " + Fx(rig.Body.ViewLinearVelocity.Z),
                    "final_angular_y " + Fx(rig.Body.ViewAngularVelocity.Y),
                });
        }

        text.Append("digest ").Append(Convert.ToHexString(digest.GetHashAndReset())).Append('\n');
        return text.ToString();
    }

    // A motor's running state as a show: present, then the age, direction and
    // target as bits; absent as a single 0.
    static string Running(MotorRunningState? state)
        => state is MotorRunningState m
            ? "1 " + Fx(m.Age) + " " + Fx3(m.Direction) + " " + Fx3(m.Target)
            : "0";

    // The motor-height rule's private measurements, read through reflection the
    // way the torque case reads the controller's internal members.
    static float FieldHeightAbove(VehicleController car)
        => (float)typeof(VehicleController)
            .GetField("_heightAbove", BindingFlags.NonPublic | BindingFlags.Instance)!
            .GetValue(car)!;

    static bool FieldMotorsOffByHeight(VehicleController car)
        => (bool)typeof(VehicleController)
            .GetField("_motorsOffByHeight", BindingFlags.NonPublic | BindingFlags.Instance)!
            .GetValue(car)!;

    // The wind rig the split tests use: an InWorldz car that reacts to wind, with a
    // steady 5 m/s wind along x at 0.5 efficiency on x and y.
    static Rig WindRig()
    {
        var rig = WindRigUnflagged();
        rig.Car.ProcessVehicleFlags(0x20000, false);
        return rig;
    }

    // The wind rig without the wind flag: the same InWorldz car with the wind
    // efficiency and a steady wind, which nothing pushes until a flag or a restored
    // record asks for it.
    static Rig WindRigUnflagged()
    {
        var rig = new Rig(new VehicleSettings { Behaviour = VehicleBehaviour.InWorldz }, Vehicle.TYPE_CAR, gravity: false);
        rig.Car.ProcessVectorVehicleParam(Vehicle.LINEAR_WIND_EFFICIENCY, new Vector3(0.5f, 0.5f, 0f));
        rig.Body.WindAt = _ => new Vector3(5f, 0f, 0f);
        return rig;
    }

    // The controller's current engine flag word. _props is private and this assembly
    // is not on the pin's InternalsVisibleTo list, so it goes through reflection, as
    // the torque case does for AddTorqueImpulse and TorqueFini.
    static int FlagsOf(VehicleController car)
    {
        FieldInfo props = typeof(VehicleController).GetField("_props", BindingFlags.Instance | BindingFlags.NonPublic)
            ?? throw new InvalidOperationException("missing _props");
        object value = props.GetValue(car)!;
        FieldInfo flags = value.GetType().GetField("Flags")
            ?? throw new InvalidOperationException("missing Flags");
        return (int)flags.GetValue(value)!;
    }

    static Rig AfterOneUpdateRig(int steps)
    {
        var rig = new Rig(new VehicleSettings { Behaviour = VehicleBehaviour.InWorldz }, Vehicle.TYPE_CAR, gravity: false);
        rig.Car.ProcessFloatVehicleParam(Vehicle.VERTICAL_ATTRACTION_TIMESCALE, 490f);
        rig.Car.ProcessFloatVehicleParam(Vehicle.VERTICAL_ATTRACTION_EFFICIENCY, 0.5f);
        rig.Tilt(5, 0);
        rig.Body.AngularVelocity = Vector3.UnitX * rig.Body.Orientation * 0.5f;
        return rig;
    }

    static string Final12(IVehicleBodyView b)
    {
        Quaternion o = b.ViewOrientation;
        Vector3 w = b.ViewAngularVelocity;
        Vector3 v = b.ViewLinearVelocity;
        return Fx(o.X) + " " + Fx(o.Y) + " " + Fx(o.Z) + " " + Fx(o.W)
            + " " + Fx(w.X) + " " + Fx(w.Y) + " " + Fx(w.Z)
            + " " + Fx(v.X) + " " + Fx(v.Y) + " " + Fx(v.Z)
            + " " + Fx(b.ViewPositionZ) + " " + Fx(b.ViewGravityFactor);
    }

    static float Internal(object target, string name)
    {
        PropertyInfo p = target.GetType().GetProperty(name, BindingFlags.Instance | BindingFlags.NonPublic | BindingFlags.Public)
            ?? throw new InvalidOperationException("missing " + name);
        return (float)p.GetValue(target)!;
    }

    static string Fx(float value) => BitConverter.SingleToInt32Bits(value).ToString("X8", CultureInfo.InvariantCulture);
    static string Fx3(Vector3 v) => Fx(v.X) + " " + Fx(v.Y) + " " + Fx(v.Z);
    static string Fx4(Quaternion q) => Fx(q.X) + " " + Fx(q.Y) + " " + Fx(q.Z) + " " + Fx(q.W);

    static string Sha(System.Collections.Generic.IReadOnlyList<string> lines)
    {
        using var sha = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
        foreach (string line in lines)
            sha.AppendData(Encoding.UTF8.GetBytes(line));
        return Convert.ToHexString(sha.GetHashAndReset());
    }

    // The recorded ordered accesses, the engine-side writebacks and the per-advance state.
    sealed class CaseLog
    {
        public readonly System.Collections.Generic.List<string> Access = new();
        public readonly System.Collections.Generic.List<string> Engine = new();
        public readonly System.Collections.Generic.List<string> State = new();
        int _seq;
        int _engineSeq;

        public void Add(string member, string op, string payload)
        {
            Access.Add(_seq.ToString(CultureInfo.InvariantCulture) + " " + member + " " + op + (payload.Length > 0 ? " " + payload : "") + "\n");
            _seq++;
        }

        public void AddEngine(string member, string op, string payload)
        {
            Engine.Add(_engineSeq.ToString(CultureInfo.InvariantCulture) + " " + member + " " + op + (payload.Length > 0 ? " " + payload : "") + "\n");
            _engineSeq++;
        }

        public void AddState(float[] state)
        {
            var tokens = new string[state.Length];
            for (int i = 0; i < state.Length; i++)
                tokens[i] = Fx(state[i]);
            State.Add(string.Join(" ", tokens) + "\n");
        }

        public string AccessSha => Sha(Access);
        public string EngineSha => Sha(Engine);
        public string StateSha => Sha(State);
    }

    // The non-logging view Final12 reads, so a case's final state does not itself log.
    interface IVehicleBodyView
    {
        Quaternion ViewOrientation { get; }
        Vector3 ViewAngularVelocity { get; }
        Vector3 ViewLinearVelocity { get; }
        float ViewPositionZ { get; }
        float ViewGravityFactor { get; }
    }

    // A mirror of the pin's BehaviourBody: a body with no contacts that takes the
    // gravity share the controller sets, keeps the velocity the controller gives it
    // and turns by its angular velocity (System.Numerics, as the pin does), on a
    // simulated clock. The access log is added; Advance and State read the backing
    // fields, so neither logs.
    sealed class LoggingBody : IVehicleBody, IVehicleBodyView
    {
        public readonly CaseLog Logs = new();

        Vector3 _position = new(128f, 128f, 100f);
        Quaternion _orientation = Quaternion.Identity;
        Vector3 _linear;
        Vector3 _angular;
        Vector3 _gravity = new(0f, 0f, -9.80665f);
        float _gravityFactor = 1f;
        float _gravityMultiplier = 1f;
        float _contactMu = float.NaN;
        double _slopeRad = 0.0;
        float _waterLevel = -100f;
        bool _holdOrientation = false;
        System.Func<Vector3, Vector3> _windAt;
        Vector3 _boundsHalfSize = Vector3.Zero;
        float _rayFloorZ = float.NaN;

        public bool Log;
        public int WindReads;
        public int RaysCast;
        public System.Func<Vector3, Vector3> WindAt
        {
            get => _windAt;
            set => _windAt = value;
        }

        // The rest rule's contact and the boat case's hull box, set by the cases
        // that need them (the pin's BehaviourBody exposes them the same way).
        public float ContactMu
        {
            get => _contactMu;
            set => _contactMu = value;
        }

        public Vector3 BoundsHalfSize
        {
            get => _boundsHalfSize;
            set => _boundsHalfSize = value;
        }

        // The motor-height rule's ray floor, set by the cases that need it; a NaN
        // floor is no floor at all.
        public float RayFloorZ
        {
            get => _rayFloorZ;
            set => _rayFloorZ = value;
        }

        public Vector3 Position
        {
            get { if (Log) Logs.Add("Position", "r", Fx3(_position)); return _position; }
            set { if (Log) Logs.Add("Position", "w", Fx3(value)); _position = value; }
        }

        public Quaternion Orientation
        {
            get { if (Log) Logs.Add("Orientation", "r", Fx4(_orientation)); return _orientation; }
            set { if (Log) Logs.Add("Orientation", "w", Fx4(value)); _orientation = value; }
        }

        public Vector3 LinearVelocity
        {
            get { if (Log) Logs.Add("LinearVelocity", "r", Fx3(_linear)); return _linear; }
            set { if (Log) Logs.Add("LinearVelocity", "w", Fx3(value)); _linear = value; }
        }

        public Vector3 AngularVelocity
        {
            get { if (Log) Logs.Add("AngularVelocity", "r", Fx3(_angular)); return _angular; }
            set { if (Log) Logs.Add("AngularVelocity", "w", Fx3(value)); _angular = value; }
        }

        public float Mass { get { if (Log) Logs.Add("Mass", "r", Fx(1000f)); return 1000f; } }
        public Vector3 InertiaDiagonal { get { if (Log) Logs.Add("InertiaDiagonal", "r", Fx3(new Vector3(200f, 400f, 500f))); return new Vector3(200f, 400f, 500f); } }

        public Vector3 Gravity
        {
            get { if (Log) Logs.Add("Gravity", "r", Fx3(_gravity)); return _gravity; }
            set => _gravity = value;
        }

        public float GravityMultiplier { get { if (Log) Logs.Add("GravityMultiplier", "r", Fx(_gravityMultiplier)); return _gravityMultiplier; } }

        public void SetGravityFactor(float factor)
        {
            if (Log) Logs.Add("SetGravityFactor", "w", Fx(factor));
            _gravityFactor = factor;
        }

        public bool HasCollision { get { bool r = !float.IsNaN(_contactMu); if (Log) Logs.Add("HasCollision", "r", r ? "1" : "0"); return r; } }

        public void AddForce(Vector3 force) { if (Log) Logs.Add("AddForce", "c", Fx3(force)); }
        public void AddTorque(Vector3 torque) { if (Log) Logs.Add("AddTorque", "c", Fx3(torque)); }
        public void KeepAwake() { if (Log) Logs.Add("KeepAwake", "c", ""); }

        public float GetTerrainHeight(Vector3 pos)
        {
            float r = 0f;
            if (Log) Logs.Add("GetTerrainHeight", "r", Fx3(pos) + " " + Fx(r));
            return r;
        }

        public float GetWaterLevel(Vector3 pos)
        {
            if (Log) Logs.Add("GetWaterLevel", "r", Fx3(pos) + " " + Fx(_waterLevel));
            return _waterLevel;
        }

        public bool TryGetBounds(out Vector3 center, out Vector3 halfSize)
        {
            center = Vector3.Zero;
            halfSize = _boundsHalfSize;
            bool hit = halfSize.X > 0f && halfSize.Y > 0f && halfSize.Z > 0f;
            if (Log)
                Logs.Add("TryGetBounds", "r", (hit ? "1" : "0") + (hit ? " " + Fx3(center) + " " + Fx3(halfSize) : ""));
            return hit;
        }

        public bool CastRayNearest(Vector3 origin, Vector3 direction, float maxDistance, out float distance)
        {
            RaysCast++;
            distance = 0f;
            bool hit;
            if (float.IsNaN(_rayFloorZ) || direction.Z >= 0f)
                hit = false;
            else
            {
                float t = (_rayFloorZ - origin.Z) / direction.Z * direction.Length();
                if (t < 0f || t > maxDistance)
                    hit = false;
                else
                {
                    distance = t;
                    hit = true;
                }
            }
            if (Log)
                Logs.Add("CastRayNearest", "r", Fx3(origin) + " " + Fx3(direction) + " " + Fx(maxDistance) + " " + (hit ? "1" : "0") + (hit ? " " + Fx(distance) : ""));
            return hit;
        }

        public bool TryGetWind(Vector3 position, out Vector3 wind)
        {
            WindReads++;
            wind = _windAt == null ? Vector3.Zero : _windAt(position);
            bool hit = _windAt != null;
            if (Log)
                Logs.Add("TryGetWind", "r", Fx3(position) + " " + (hit ? "1" : "0") + (hit ? " " + Fx3(wind) : ""));
            return hit;
        }

        // The engine's step for this body, as the pin's BehaviourBody.Advance runs it.
        public void Advance(double h)
        {
            _linear = _linear + _gravity * (_gravityFactor * (float)h);
            if (!float.IsNaN(_contactMu))
            {
                var normal = new Vector3((float)Math.Sin(_slopeRad), 0f, (float)Math.Cos(_slopeRad));
                _linear = _linear - normal * Vector3.Dot(_linear, normal);
                float along = _linear.Length();
                if (along > 0f)
                {
                    float slow = (float)(_contactMu * -_gravity.Z * Math.Cos(_slopeRad) * h);
                    _linear = _linear * (Math.Max(0f, along - slow) / along);
                }
            }
            _position = _position + _linear * (float)h;
            if (_holdOrientation)
                return;
            Vector3 w = _angular;
            float speed = w.Length();
            if (speed <= 0f)
                return;
            var turn = System.Numerics.Quaternion.CreateFromAxisAngle(new System.Numerics.Vector3(w.X, w.Y, w.Z) / speed, (float)(speed * h));
            var now = new System.Numerics.Quaternion(_orientation.X, _orientation.Y, _orientation.Z, _orientation.W);
            var next = System.Numerics.Quaternion.Normalize(System.Numerics.Quaternion.Concatenate(now, turn));
            _orientation = new Quaternion(next.X, next.Y, next.Z, next.W);
        }

        public void RecordState() =>
            Logs.AddState(new[]
            {
                _orientation.X, _orientation.Y, _orientation.Z, _orientation.W,
                _angular.X, _angular.Y, _angular.Z,
                _linear.X, _linear.Y, _linear.Z,
                _position.Z, _gravityFactor,
            });

        // The non-logging view.
        public Quaternion ViewOrientation => _orientation;
        public Vector3 ViewAngularVelocity => _angular;
        public Vector3 ViewLinearVelocity => _linear;
        public float ViewPositionZ => _position.Z;
        public float ViewGravityFactor => _gravityFactor;
    }

    // The pin's CountingBody for the torque test, with the access log added and the
    // interface defaults the pin's CountingBody inherits, overridden so they log.
    // SetGravityFactor stays the pin's no-op, so the view's gravity factor is the 1 it
    // never stores; the call itself is still recorded.
    sealed class CountingBody : IVehicleBody, IVehicleBodyView
    {
        public readonly CaseLog Logs = new();
        public bool Log;
        public int TorqueCalls;
        public int ForceCalls;

        Vector3 _position = new(128f, 128f, 100f);
        Quaternion _orientation = Quaternion.Identity;
        Vector3 _linear;
        Vector3 _angular;

        public Vector3 Position
        {
            get { if (Log) Logs.Add("Position", "r", Fx3(_position)); return _position; }
            set { if (Log) Logs.Add("Position", "w", Fx3(value)); _position = value; }
        }

        public Quaternion Orientation
        {
            get { if (Log) Logs.Add("Orientation", "r", Fx4(_orientation)); return _orientation; }
            set { if (Log) Logs.Add("Orientation", "w", Fx4(value)); _orientation = value; }
        }

        public Vector3 LinearVelocity
        {
            get { if (Log) Logs.Add("LinearVelocity", "r", Fx3(_linear)); return _linear; }
            set { if (Log) Logs.Add("LinearVelocity", "w", Fx3(value)); _linear = value; }
        }

        public Vector3 AngularVelocity
        {
            get { if (Log) Logs.Add("AngularVelocity", "r", Fx3(_angular)); return _angular; }
            set { if (Log) Logs.Add("AngularVelocity", "w", Fx3(value)); _angular = value; }
        }

        public float Mass { get { if (Log) Logs.Add("Mass", "r", Fx(1000f)); return 1000f; } }
        public Vector3 InertiaDiagonal { get { if (Log) Logs.Add("InertiaDiagonal", "r", Fx3(new Vector3(200f, 400f, 500f))); return new Vector3(200f, 400f, 500f); } }
        public Vector3 Gravity { get { if (Log) Logs.Add("Gravity", "r", Fx3(Vector3.Zero)); return Vector3.Zero; } }
        public void SetGravityFactor(float factor) { if (Log) Logs.Add("SetGravityFactor", "w", Fx(factor)); }
        public bool HasCollision { get { if (Log) Logs.Add("HasCollision", "r", "0"); return false; } }
        public float GravityMultiplier { get { if (Log) Logs.Add("GravityMultiplier", "r", Fx(1f)); return 1f; } }

        public void AddForce(Vector3 force) { ForceCalls++; if (Log) Logs.Add("AddForce", "c", Fx3(force)); }
        public void AddTorque(Vector3 torque) { TorqueCalls++; if (Log) Logs.Add("AddTorque", "c", Fx3(torque)); }
        public void KeepAwake() { if (Log) Logs.Add("KeepAwake", "c", ""); }
        public float GetTerrainHeight(Vector3 pos) { float r = 0f; if (Log) Logs.Add("GetTerrainHeight", "r", Fx3(pos) + " " + Fx(r)); return r; }
        public float GetWaterLevel(Vector3 pos) { if (Log) Logs.Add("GetWaterLevel", "r", Fx3(pos) + " " + Fx(-100f)); return -100f; }

        public bool TryGetBounds(out Vector3 center, out Vector3 halfSize)
        {
            center = Vector3.Zero;
            halfSize = Vector3.Zero;
            if (Log) Logs.Add("TryGetBounds", "r", "0");
            return false;
        }

        public bool CastRayNearest(Vector3 origin, Vector3 direction, float maxDistance, out float distance)
        {
            distance = 0f;
            if (Log) Logs.Add("CastRayNearest", "r", Fx3(origin) + " " + Fx3(direction) + " " + Fx(maxDistance) + " 0");
            return false;
        }

        public bool TryGetWind(Vector3 position, out Vector3 wind)
        {
            wind = Vector3.Zero;
            if (Log) Logs.Add("TryGetWind", "r", Fx3(position) + " 0");
            return false;
        }

        public Quaternion ViewOrientation => _orientation;
        public Vector3 ViewAngularVelocity => _angular;
        public Vector3 ViewLinearVelocity => _linear;
        public float ViewPositionZ => _position.Z;
        public float ViewGravityFactor => 1f;
    }

    // A mirror of the pin's BehaviourRig: the body, the controller on the injected
    // clock, and the step helpers. The constructor's disables run in the pin's order.
    sealed class Rig
    {
        public readonly LoggingBody Body = new();
        public readonly VehicleController Car;
        double _now;

        public Rig(VehicleSettings settings, Vehicle type, bool gravity)
        {
            Car = new VehicleController(Body) { Settings = settings };
            Car.Clock = () => T0.AddTicks((long)(_now * TimeSpan.TicksPerSecond));
            Car.ProcessTypeChange(type);
            if (!gravity)
                Body.Gravity = Vector3.Zero;
            Car.ProcessFloatVehicleParam(Vehicle.VERTICAL_ATTRACTION_TIMESCALE, 1000f);
            Car.ProcessFloatVehicleParam(Vehicle.BANKING_EFFICIENCY, 0f);
            Car.ProcessFloatVehicleParam(Vehicle.LINEAR_DEFLECTION_TIMESCALE, 1000f);
            Car.ProcessFloatVehicleParam(Vehicle.ANGULAR_DEFLECTION_TIMESCALE, 1000f);
            Car.ProcessFloatVehicleParam(Vehicle.HOVER_TIMESCALE, 1000f);
            Car.ProcessFloatVehicleParam(Vehicle.BUOYANCY, 0f);
            Car.ProcessVectorVehicleParam(Vehicle.LINEAR_FRICTION_TIMESCALE, new Vector3(1000f));
            Car.ProcessVectorVehicleParam(Vehicle.ANGULAR_FRICTION_TIMESCALE, new Vector3(1000f));
            Car.ProcessVehicleFlags((int)ExtendedVehicleFlags.LimitMotorUp, true);
        }

        public void StepUpdate(double h, int collisionSteps)
        {
            Car.BeginUpdate((float)h);
            double sub = h / collisionSteps;
            for (int i = 0; i < collisionSteps; i++)
            {
                Car.StepOnce((float)sub, Body);
                Body.Advance(sub);
                Body.RecordState();
                _now += sub;
            }
        }

        public void Step(double h)
        {
            Car.Step((float)h);
            Body.Advance(h);
            Body.RecordState();
            _now += h;
        }

        public void Tilt(double rollDegrees, double pitchDegrees)
            => Body.Orientation = Quaternion.CreateFromAxisAngle(Vector3.UnitY, (float)(pitchDegrees * (Math.PI / 180.0)))
                * Quaternion.CreateFromAxisAngle(Vector3.UnitX, (float)(rollDegrees * (Math.PI / 180.0)));
    }
}
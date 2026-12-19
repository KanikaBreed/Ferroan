// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// Records the IVehicleBody replay the vehicle chain closes on (Q160 / P3.20a):
// the VehicleStepSplitTests sequences run against the pinned VehicleController
// on a body with no engine, plus the whole-step fallback (JoltPrim.StepVehicleInEngine's
// `_vehicle.Step(timeStep)` when no provider is attached). Every ordered read and
// write the controller makes to the body is recorded, per collision step, with the
// state the body takes after each advance. The clock is injected (t0 = 2000-01-01
// UTC), so a stepped case is reproducible.
//
// The Q162 / P3.20c cases extend it over the angular half of StepCore: the signed
// angular motor and its held value in both behaviours, zero input and decay, the
// angular friction, InWorldz's banking turn (the direction the roll asks for, its
// LIMIT_MOTOR_UP air fade, the roll flip between Updates at two collision steps),
// the LimitRollOnly tenth of pitch righting, and the cited parameter keys.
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
//   VehicleController.cs 2122-2383    hover, the whole region: HoverTarget's choice of
//                                     the height from the four flags (Q163 / P3.21a),
//                                     the spring, UpOnlyCrossing, HoverFromAbove and
//                                     InWorldz's hover law
//   VehicleController.cs 2407-2543    the vertical attractor and the roll it owns
//   VehicleController.cs 2659-2756    banking
//   VehicleController.cs 2966-2977    the linear motor's offset turn
//   VehicleController.cs 3040-3115    InWorldz's motor-height rule: the down rays, the
//                                     measured height and the motors-off clock
//   VehicleController.cs 3122-3413    the angular motor and friction in both modes: the
//                                     documented step, InWorldz's halcyon motor and its
//                                     banking turn, and ChangeToWorld
//   VehicleController.cs 3438-3540    mouselook: MouselookMotor and SimulateMouselookInput
//   VehicleController.cs 513-578      the float param clamps Q162 cites (the deflection
//                                     pair, the motor times and decay, the banking
//                                     keys, the azimuth and the inverted modifier)
//   VehicleController.cs 777-792      HeldAngularMotor: InWorldz holds each axis,
//                                     Second Life scales the magnitude
//   VehicleController.cs 1546-1635    MoveAngular, the angular rate limiter, MotorDecayStart
//                                     and the documented MotorStep
//   VehicleController.cs 2557-2626    the attractor's strength, the LimitRollOnly pitch
//                                     share and InWorldz's attractor
//   VehicleController.cs 2841-2869    the halcyon motor clock and StepsDue
//   VehicleProperties.cs 1-65 83-104  the header the row cites and the float key enum
//                                     the banking and motor cases read
//   VehicleDynamicsState.cs 1-65 82-117
//                                     the header the row cites and the state fields
//                                     the shows read
//   VehicleLimits.cs 80-130           the constants the new cases act on
//   HalcyonVehicleLaws.cs 79-102 141-196 342-369 504-616 623-647
//                                     the motors-off-above-height rule, the grip and
//                                     growth laws, the attractor push and damping,
//                                     the tilt angle, the hover law and the banking
//                                     turn, and BoatLeadingEdgeOnGround
//   VehicleSpring.cs 12-82            the damped spring the hover cases ride on
//   Harness.cs 385-389 599-603         the course's own Course.Ground 25 m and
//                                     Course.Water 20 m, the unequal water and land
//                                     Q163's hover-flag cases inject, and the box
//                                     centre AddBoxOnGround puts the named critically
//                                     damped settle's 1 m body at, Ground + 0.5 + 0.02
//
// Q163 (P3.21a) adds the hover-flag cases 12a-12k. The row's own cited test,
// VehicleHoverTests.cs, is byte-identical at both pins (212 lines at each): the flags
// theory at 111-124, the global-height precedence at 130-141, the both-flags pair at
// 143-158 and the named critically damped settle at 61-66, whose StartHeight 0.52 is
// AddBoxOnGround's 599-603. This oracle builds the Jolt pin, Pin9 41f18f983b, and the
// two pins' whole Hover region, VehicleController.cs 2122-2383 at Pin9 and
// 2154-2415 at Pin10, is byte-identical, so the choice of height the cases record is
// the pinned C#'s under either reading of the row.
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
    internal const float Update = 1f / 45f;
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
        text.Append("source VehicleController.cs 1-65 184 232-273 292-301 307 312 328 375-382 388-391 394-430 462-505 513-578 777-792 822-874 875-901 906-1010 1018-1249 1251-1343 1357-1520 1546-1635 1636-1698 1817-1875 2032-2078 2122-2383 2407-2543 2557-2626 2659-2756 2841-2869 2966-2977 3040-3115 3122-3413 3438-3540\n");
        text.Append("source HalcyonVehicleLaws.cs 79-102 141-196 342-369 504-616 623-647\n");
        text.Append("source VehicleProperties.cs 1-65 83-104\n");
        text.Append("source VehicleDynamicsState.cs 1-65 82-117\n");
        text.Append("source VehicleLimits.cs 80-130\n");
        text.Append("source VehicleSpring.cs 12-82\n");
        text.Append("source VehicleStepProvider.cs 30-160\n");
        text.Append("source JoltPrim.cs 944-958 2536 2663-2678\n");
        text.Append("source VehicleStepSplitTests.cs 24-156\n");
        text.Append("source VehicleStateQueueTests.cs 14-129\n");
        text.Append("source VehicleBehaviourRig.cs 19-137\n");
        text.Append("source IVehicleBody.cs 42-100\n");
        text.Append("source Harness.cs 385-389 599-603\n");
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

        // ---- 12a-12k. Q163 (P3.21a): the four hover flags. The body carries the
        // harness course's own unequal pair, `Course.Ground` 25 m and `Course.Water`
        // 20 m (Harness.cs 385-389), so HOVER_WATER_ONLY, HOVER_TERRAIN_ONLY,
        // HOVER_GLOBAL_HEIGHT and no flag at all land at four different heights, and
        // the access log says which of the two heights the controller read: a
        // water-only hover reads `GetWaterLevel` and never `GetTerrainHeight`, a
        // terrain-only hover the other way round, the global height reads neither and
        // the pair with no flag reads both. Each case puts the body above and below
        // its target as the row asks, and records the target the pin's own
        // `HoverTarget` computes (through reflection, as `FlagsOf` does) beside the
        // run's final state, so the replay compares the height the pin chose rather
        // than a number this file transcribed. ----

        // One hover-flag case. The flags and the hover parameters are set the way a
        // script sets them, through the controller's own processors, and the case's
        // own operation string is built from the enum members it passes, so it cannot
        // drift from what the run was given.
        void HoverFlagCase(
            string name,
            string mode,
            VehicleBehaviour behaviour,
            int[] removeFlags,
            int[] addFlags,
            float buoyancy,
            float timescale,
            float efficiency,
            float height,
            float startZ,
            int updates)
        {
            var rig = new Rig(new VehicleSettings { Behaviour = behaviour }, Vehicle.TYPE_CAR, gravity: true);
            rig.Body.TerrainLevel = 25f;
            rig.Body.WaterLevel = 20f;
            var words = new List<string>();
            foreach (int flag in removeFlags)
            {
                rig.Car.ProcessVehicleFlags(flag, true);
                words.Add(((ExtendedVehicleFlags)flag).ToString() + " removed;");
            }
            foreach (int flag in addFlags)
            {
                rig.Car.ProcessVehicleFlags(flag, false);
                words.Add(((ExtendedVehicleFlags)flag).ToString() + ";");
            }
            rig.Car.ProcessFloatVehicleParam(Vehicle.BUOYANCY, buoyancy);
            rig.Car.ProcessFloatVehicleParam(Vehicle.HOVER_TIMESCALE, timescale);
            rig.Car.ProcessFloatVehicleParam(Vehicle.HOVER_EFFICIENCY, efficiency);
            rig.Car.ProcessFloatVehicleParam(Vehicle.HOVER_HEIGHT, height);
            rig.Body.Position = new Vector3(128f, 128f, startZ);
            rig.Body.Log = true;
            for (int i = 0; i < updates; i++)
                rig.StepUpdate(Update, 1);
            rig.Body.Log = false;
            (bool on, float target, bool upOnly) = HoverTargetOf(rig.Car);
            string op = "rig car " + mode + " gravity=true; terrain 25, water 20; "
                + string.Join(' ', words)
                + " BUOYANCY=" + buoyancy.ToString(CultureInfo.InvariantCulture)
                + "; HOVER_TIMESCALE=" + timescale.ToString(CultureInfo.InvariantCulture)
                + "; HOVER_EFFICIENCY=" + efficiency.ToString(CultureInfo.InvariantCulture)
                + "; HOVER_HEIGHT=" + height.ToString(CultureInfo.InvariantCulture)
                + "; body z=" + startZ.ToString(CultureInfo.InvariantCulture)
                + "; " + updates.ToString(CultureInfo.InvariantCulture) + "x StepUpdate(Update,1)";
            Case(
                name,
                op,
                rig.Body.Logs,
                Final12(rig.Body),
                new[]
                {
                    "final_z " + Fx(rig.Body.ViewPositionZ),
                    "final_linear_z " + Fx(rig.Body.ViewLinearVelocity.Z),
                    "final_gravity_factor " + Fx(rig.Body.ViewGravityFactor),
                    "terrain " + Fx(rig.Body.TerrainLevel),
                    "water " + Fx(rig.Body.WaterLevel),
                    "flags " + FlagsOf(rig.Car).ToString("X8", CultureInfo.InvariantCulture),
                    "hover_on " + (on ? "1" : "0"),
                    "hover_target " + Fx(target),
                    "hover_up_only " + (upOnly ? "1" : "0"),
                });
        }

        const int WaterOnly = (int)ExtendedVehicleFlags.HoverWaterOnly;
        const int TerrainOnly = (int)ExtendedVehicleFlags.HoverTerrainOnly;
        const int GlobalHeight = (int)ExtendedVehicleFlags.HoverGlobalHeight;
        const int UpOnly = (int)ExtendedVehicleFlags.HoverUpOnly;
        const string SecondLifeMode = "documented secondlife";
        const string InWorldzMode = "inworldz";

        // Every case below keeps its body above the injected ground. The pin's
        // BeginUpdate lifts a vehicle whose centre is more than
        // VehicleLimits.MaxGroundPenetration (-0.5 m) under the terrain, at up to
        // GroundLiftMax 10 m/s (VehicleController.cs 1062-1088), and that lift would
        // answer for the hover: a first draft of the global-height cases put the body
        // at 9 m under a 25 m ground and the run was that lift, not the spring.

        // Water only, over the water at 20 m plus 8: the vehicle starts a metre above
        // its height and the plain spring brings it down to it.
        HoverFlagCase("hover-water-only", SecondLifeMode, VehicleBehaviour.SecondLife,
            new[] { UpOnly }, new[] { WaterOnly }, 1f, 1f, 1f, 8f, 29f, 300);
        // Terrain only, over the ground at 25 m plus 8: the same hover height where the
        // water-only case settled 5 m lower, and the body starts a metre below.
        HoverFlagCase("hover-terrain-only", SecondLifeMode, VehicleBehaviour.SecondLife,
            new[] { UpOnly }, new[] { TerrainOnly }, 1f, 1f, 1f, 8f, 32f, 300);
        // The global height: the hover height is the target itself and neither the
        // ground nor the water is read, so the height is the pin's own 40 m
        // (VehicleHoverTests.cs 115) and not the 60 m or 65 m the two flags alone
        // would give over this course's 20 m water and 25 m ground. The body starts a
        // metre above it and the critically damped spring brings it down.
        HoverFlagCase("hover-global-height", SecondLifeMode, VehicleBehaviour.SecondLife,
            new[] { UpOnly }, new[] { GlobalHeight }, 1f, 1f, 1f, 40f, 41f, 300);
        // Both flags with the global height clear: the vehicle hovers over both, that
        // is over the higher of the water and the ground, 25 m plus 8.
        HoverFlagCase("hover-water-and-terrain-flags", SecondLifeMode, VehicleBehaviour.SecondLife,
            new[] { UpOnly }, new[] { WaterOnly, TerrainOnly }, 1f, 1f, 1f, 8f, 32f, 300);
        // Neither flag: the same higher of the two, and the run the pair above must
        // agree with (VehicleHoverTests.cs 143-158 compares the two).
        HoverFlagCase("hover-no-hover-flag", SecondLifeMode, VehicleBehaviour.SecondLife,
            new[] { UpOnly }, new int[0], 1f, 1f, 1f, 8f, 32f, 300);
        // The global height with another hover flag set with it: the global wins, as
        // the flag's own page documents and InWorldz's hover does, at the pin's own 40 m
        // (VehicleHoverTests.cs 130-141, whose comment at 128-129 is the reason: "a
        // vehicle that wrongly used either would settle there plus the height, not at
        // 40 m"). Over this course the wrong answers are 60 m over the water, 65 m over
        // the ground and 65 m over both.
        HoverFlagCase("hover-global-height-wins", SecondLifeMode, VehicleBehaviour.SecondLife,
            new[] { UpOnly }, new[] { GlobalHeight, WaterOnly, TerrainOnly }, 1f, 1f, 1f, 40f, 41f, 300);
        // HOVER_UP_ONLY over the water, the body above its height: hover does not push
        // down, so nothing holds it and the gravity buoyancy no longer cancels above the
        // height pulls it down. Over the ground the same start would be below the
        // height and the spring would have pushed it up.
        HoverFlagCase("hover-up-only-water-above", SecondLifeMode, VehicleBehaviour.SecondLife,
            new int[0], new[] { WaterOnly, UpOnly }, 1f, 2f, 1f, 8f, 29f, 6);
        // HOVER_UP_ONLY at the global height, the body a metre below it: the spring
        // lifts it toward the pin's own 40 m and never pushes down. The pin has no
        // up-only-at-the-global-height row, so this is the course's own 40 m rather
        // than a number of its own: over the ground or the water the same start would
        // sit 26 or 21 m below a target of 65 or 60 m and the spring would lift it far
        // harder, and the gravity share would still be zero.
        HoverFlagCase("hover-up-only-global-below", SecondLifeMode, VehicleBehaviour.SecondLife,
            new int[0], new[] { GlobalHeight, UpOnly }, 1f, 2f, 1f, 40f, 39f, 60);
        // The row's named critically damped case, `VehicleHoverTests.cs`
        // `It_settles_on_its_hover_height` (61-66): the course's ground at 25 m with
        // the harness's own box centre on it, `AddBoxOnGround` putting a 1 m box at
        // Ground + 0.5 + 0.02 (Harness.cs 599-603, the test's `StartHeight` 0.52 at
        // 24), hover 5 m, timescale 2 s and efficiency 1, the full 30 s the test runs
        // and no flag, so the base is the higher of the two heights. The critically
        // damped spring has no overshoot, so the peak is the height it ends on.
        // The rig is this channel's car rather than the scenario's balloon: with
        // HOVER_UP_ONLY removed the car's flags are 0x03 and the balloon's 0x00, and
        // the two bits that differ, NoDeflectionUp and LimitRollOnly, are not ones
        // the hover reads; BUOYANCY is the scenario's 1 and the height, the start and
        // the 30 s are the test's, so HoverTarget and the spring see the same run.
        HoverFlagCase("hover-critically-damped-settle", SecondLifeMode, VehicleBehaviour.SecondLife,
            new[] { UpOnly }, new int[0], 1f, 2f, 1f, 5f, 25.52f, 1350);
        // InWorldz's hover over the water: Halcyon's law, and no gravity while it acts,
        // whatever the buoyancy. The water-only flag reaches that path the same way.
        HoverFlagCase("hover-inworldz-water-only", InWorldzMode, VehicleBehaviour.InWorldz,
            new[] { UpOnly }, new[] { WaterOnly }, 0f, 0.5f, 0.5f, 8f, 27f, 300);
        // InWorldz with HOVER_UP_ONLY and positive buoyancy: the buoyant up-only hover
        // is a plain hover (VehicleController.cs 2334-2340 at the Jolt pin; the whole
        // Hover region, 2122-2383, is byte-identical at Pin10), so a body above its
        // height is pushed down to it rather than left to the gravity that buoyancy no
        // longer cancels above it.
        HoverFlagCase("hover-inworldz-up-only-buoyant", InWorldzMode, VehicleBehaviour.InWorldz,
            new int[0], new[] { WaterOnly, UpOnly }, 1f, 0.5f, 0.5f, 8f, 29f, 300);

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

        // ---- 24. The failed crossing's motor stop on the host that steps inside
        // its collision steps (VehicleStateQueueTests.cs 61-81, the stop the
        // crossing failure queues, JoltPrim.cs 944-958): StopMotors is reported
        // off at once - LinearMotorSet reads the pending stop - but it lands at
        // the next Update, never inside one. The car runs under its motors for
        // 0.8 s (a gap of over a second would let CheckResetMotors release them
        // by itself, and ResetDynamics 1661-1698 would zero the deltas the stop
        // keeps), the stop is queued mid-Update, the car is driven through the
        // Update, and the next Update takes it: both decay clocks read positive
        // infinity, the four target words and the banking pair zero, and the
        // directions and the deltas are kept as settings (StopMotorsNow
        // 875-901 writes neither them nor the banking turn's rate). Two more
        // collision steps run with the motors off. ----
        foreach (int n in new[] { 1, 3 })
        {
            var rig = RunningCar(defer: true);
            for (int i = 0; i < 36; i++)
                rig.StepUpdate(Update, 1);
            rig.Car.BeginUpdate(Update);
            float age = Internal(rig.Car, "LinearMotorAge");
            rig.Body.Log = true;
            rig.Car.StopMotors();
            for (int i = 0; i < n; i++)
            {
                rig.Car.StepOnce(Update / n, rig.Body);
                rig.Body.Advance(Update / n);
                rig.Body.RecordState();
            }
            float speedBeforeLanding = rig.Body.ViewLinearVelocity.X;
            bool midLinearSet = rig.Car.LinearMotorSet;
            rig.Car.GetRunningMotors(out MotorRunningState? midLinear, out MotorRunningState? midAngular);
            DynWords mid = new DynWords(Dyn(rig.Car));
            rig.Car.BeginUpdate(Update);
            for (int i = 0; i < 2; i++)
            {
                rig.Car.StepOnce(Update / 2, rig.Body);
                rig.Body.Advance(Update / 2);
                rig.Body.RecordState();
            }
            rig.Body.Log = false;
            DynWords landed = new DynWords(Dyn(rig.Car));
            rig.Car.GetRunningMotors(out MotorRunningState? offLinear, out MotorRunningState? offAngular);
            Case(
                "stop-motors-during-update-n" + n.ToString(CultureInfo.InvariantCulture),
                "running car documented secondlife gravity=false (linear (8,0,0), angular (0,0,1) set, 2 collision steps); "
                    + "36x StepUpdate(Update,1) as run-up (the clock reaches 0.8 s, then is frozen by the manual loops); "
                    + "BeginUpdate(Update); StopMotors(); " + n + "x{StepOnce(Update/" + n.ToString(CultureInfo.InvariantCulture)
                    + ");Advance;RecordState}; BeginUpdate(Update); 2x{StepOnce(Update/2);Advance;RecordState}",
                rig.Body.Logs,
                Final12(rig.Body),
                new[]
                {
                    "age_before_stop " + Fx(age),
                    "speed_before_landing " + Fx(speedBeforeLanding),
                    "speed_after_off_steps " + Fx(rig.Body.ViewLinearVelocity.X),
                    "mid_linear_motor_set " + (midLinearSet ? "1" : "0"),
                    "mid_running_linear " + Running(midLinear),
                    "mid_running_angular " + Running(midAngular),
                    "mid_linear_decay " + Fx(mid.LinearDecayIndex),
                    "mid_angular_decay " + Fx(mid.AngularDecayIndex),
                    "mid_linear_direction " + Fx3(mid.LinearDirection),
                    "mid_linear_delta " + Fx3(mid.TargetLinearDelta),
                    "landed_linear_motor_set " + (rig.Car.LinearMotorSet ? "1" : "0"),
                    "landed_angular_motor_set " + (InternalBool(rig.Car, "AngularMotorSet") ? "1" : "0"),
                    "landed_running_linear " + Running(offLinear),
                    "landed_running_angular " + Running(offAngular),
                    "landed_linear_decay " + Fx(landed.LinearDecayIndex),
                    "landed_angular_decay " + Fx(landed.AngularDecayIndex),
                    "landed_linear_target " + Fx3(landed.LinearTargetVelocity),
                    "landed_angular_target " + Fx3(landed.AngularTargetVelocity),
                    "landed_banking " + Fx(landed.BankingDirection) + " " + Fx(landed.BankingTargetVelocity),
                    "landed_linear_direction " + Fx3(landed.LinearDirection),
                    "landed_angular_direction " + Fx3(landed.AngularDirection),
                    "landed_linear_delta " + Fx3(landed.TargetLinearDelta),
                    "landed_angular_delta " + Fx3(landed.TargetAngularDelta),
                });
        }

        // ---- 25. The same stop on a host that does not defer acts at once
        // (VehicleStateQueueTests.cs 83-93): the words are off when the call
        // returns, and the Update and the steps that follow run with the motors
        // off and the directions and the deltas kept. ----
        {
            var rig = RunningCar(defer: false);
            for (int i = 0; i < 36; i++)
                rig.StepUpdate(Update, 1);
            rig.Body.Log = true;
            rig.Car.StopMotors();
            DynWords stopped = new DynWords(Dyn(rig.Car));
            bool setAfterCall = rig.Car.LinearMotorSet;
            rig.Car.BeginUpdate(Update);
            for (int i = 0; i < 2; i++)
            {
                rig.Car.StepOnce(Update / 2, rig.Body);
                rig.Body.Advance(Update / 2);
                rig.Body.RecordState();
            }
            rig.Body.Log = false;
            DynWords after = new DynWords(Dyn(rig.Car));
            Case(
                "stop-motors-acts-at-once",
                "running car documented secondlife gravity=false, no defer (the motor sets act at once); "
                    + "36x StepUpdate(Update,1) as run-up; StopMotors(); BeginUpdate(Update); "
                    + "2x{StepOnce(Update/2);Advance;RecordState}; clock frozen by the manual loops",
                rig.Body.Logs,
                Final12(rig.Body),
                new[]
                {
                    "set_after_call " + (setAfterCall ? "1" : "0"),
                    "stopped_linear_decay " + Fx(stopped.LinearDecayIndex),
                    "stopped_angular_decay " + Fx(stopped.AngularDecayIndex),
                    "stopped_linear_target " + Fx3(stopped.LinearTargetVelocity),
                    "stopped_angular_target " + Fx3(stopped.AngularTargetVelocity),
                    "stopped_banking " + Fx(stopped.BankingDirection) + " " + Fx(stopped.BankingTargetVelocity),
                    "stopped_linear_direction " + Fx3(stopped.LinearDirection),
                    "stopped_linear_delta " + Fx3(stopped.TargetLinearDelta),
                    "after_linear_decay " + Fx(after.LinearDecayIndex),
                    "after_angular_decay " + Fx(after.AngularDecayIndex),
                    "after_linear_direction " + Fx3(after.LinearDirection),
                    "final_linear_x " + Fx(rig.Body.ViewLinearVelocity.X),
                });
        }

        // ---- 26. The order of the calls is the order they act in (VehicleStateQueueTests.cs
        // 95-105, the first half): a motor set made after a queued stop starts the motor at
        // the next Update. The stop lands first, then MoveLinear restarts the linear motor's
        // decay clock and keeps its new direction; the angular motor stays off. ----
        {
            var rig = RunningCar(defer: true);
            rig.Body.Log = true;
            rig.Car.StopMotors();
            rig.Car.ProcessVectorVehicleParam(Vehicle.LINEAR_MOTOR_DIRECTION, new Vector3(3f, 0f, 0f));   // after the stop
            rig.Car.BeginUpdate(Update);
            bool linearSet = rig.Car.LinearMotorSet;
            bool angularSet = InternalBool(rig.Car, "AngularMotorSet");
            DynWords landed = new DynWords(Dyn(rig.Car));
            for (int i = 0; i < 2; i++)
            {
                rig.Car.StepOnce(Update / 2, rig.Body);
                rig.Body.Advance(Update / 2);
                rig.Body.RecordState();
            }
            rig.Body.Log = false;
            Case(
                "stop-then-motor-set-runs",
                "running car documented secondlife gravity=false deferred; StopMotors(); "
                    + "LINEAR_MOTOR_DIRECTION=(3,0,0) after the stop; BeginUpdate(Update); "
                    + "2x{StepOnce(Update/2);Advance;RecordState}",
                rig.Body.Logs,
                Final12(rig.Body),
                new[]
                {
                    "linear_motor_set " + (linearSet ? "1" : "0"),
                    "angular_motor_set " + (angularSet ? "1" : "0"),
                    "landed_linear_decay " + Fx(landed.LinearDecayIndex),
                    "landed_angular_decay " + Fx(landed.AngularDecayIndex),
                    "landed_linear_direction " + Fx3(landed.LinearDirection),
                    "landed_linear_delta " + Fx3(landed.TargetLinearDelta),
                    "landed_angular_direction " + Fx3(landed.AngularDirection),
                    "final_linear_x " + Fx(rig.Body.ViewLinearVelocity.X),
                });
        }

        // ---- 27. The same test's second half (VehicleStateQueueTests.cs 107-111): a
        // motor set made before a queued stop is dropped when the stop is made
        // (StopMotors 878-891 clears the pending sets), so the next Update lands
        // the stop alone: both motors off, and the direction and the delta the
        // dropped set never reached - still the running motor's (8,0,0) and its
        // (8,0,0). ----
        {
            var rig = RunningCar(defer: true);
            rig.Body.Log = true;
            rig.Car.ProcessVectorVehicleParam(Vehicle.LINEAR_MOTOR_DIRECTION, new Vector3(3f, 0f, 0f));   // before the stop
            rig.Car.StopMotors();
            rig.Car.BeginUpdate(Update);
            bool linearSet = rig.Car.LinearMotorSet;
            bool angularSet = InternalBool(rig.Car, "AngularMotorSet");
            DynWords landed = new DynWords(Dyn(rig.Car));
            for (int i = 0; i < 2; i++)
            {
                rig.Car.StepOnce(Update / 2, rig.Body);
                rig.Body.Advance(Update / 2);
                rig.Body.RecordState();
            }
            rig.Body.Log = false;
            Case(
                "motor-set-then-stop-dropped",
                "running car documented secondlife gravity=false deferred; LINEAR_MOTOR_DIRECTION=(3,0,0) before the stop; "
                    + "StopMotors(); BeginUpdate(Update); 2x{StepOnce(Update/2);Advance;RecordState}",
                rig.Body.Logs,
                Final12(rig.Body),
                new[]
                {
                    "linear_motor_set " + (linearSet ? "1" : "0"),
                    "angular_motor_set " + (angularSet ? "1" : "0"),
                    "landed_linear_decay " + Fx(landed.LinearDecayIndex),
                    "landed_angular_decay " + Fx(landed.AngularDecayIndex),
                    "landed_linear_direction " + Fx3(landed.LinearDirection),
                    "landed_linear_delta " + Fx3(landed.TargetLinearDelta),
                    "landed_angular_direction " + Fx3(landed.AngularDirection),
                    "final_linear_x " + Fx(rig.Body.ViewLinearVelocity.X),
                });
        }

        // ---- 28. The banking pair the stop zeroes, on the mode the row proves: an
        // InWorldz car banked by its roll (SimulateBanking 2659-2726 writes
        // BankingDirection from the roll in every collision step), with the queued
        // stop landing at the next Update. The words are recorded before the call,
        // after it (still banked while the stop waits), after it lands (both zero,
        // with the decay clocks at positive infinity and the directions kept), and
        // after two more steps - InWorldz re-derives the banking word from the roll
        // every step, and the recording carries what the pin then does. The linear
        // motor asks 0.4 m/s and the run is three steps, so the car stays under the
        // motor-height rule's 0.5 m/s (3071-3077): the rule is off below it and the
        // motors are still the stop's to stop. The capture refuses a rig that did
        // not bank. ----
        {
            var rig = new Rig(new VehicleSettings { Behaviour = VehicleBehaviour.InWorldz }, Vehicle.TYPE_CAR, gravity: false);
            rig.Car.DeferStateChanges = true;
            rig.Car.ProcessFloatVehicleParam(Vehicle.BANKING_EFFICIENCY, 0.5f);
            rig.Car.ProcessFloatVehicleParam(Vehicle.BANKING_MIX, 0f);
            rig.Car.ProcessFloatVehicleParam(Vehicle.BANKING_TIMESCALE, 2f);
            rig.Car.ProcessVectorVehicleParam(Vehicle.LINEAR_MOTOR_DIRECTION, new Vector3(0.4f, 0f, 0f));
            rig.Car.ProcessVectorVehicleParam(Vehicle.ANGULAR_MOTOR_DIRECTION, new Vector3(0f, 0f, 1f));
            rig.Tilt(15, 0);
            for (int i = 0; i < 3; i++)
                rig.StepUpdate(Update, 1);
            DynWords banked = new DynWords(Dyn(rig.Car));
            if (banked.BankingDirection == 0f)
                throw new InvalidOperationException("the rig did not bank");
            rig.Body.Log = true;
            rig.Car.StopMotors();
            DynWords queued = new DynWords(Dyn(rig.Car));
            rig.Car.BeginUpdate(Update);
            DynWords landed = new DynWords(Dyn(rig.Car));
            for (int i = 0; i < 2; i++)
            {
                rig.Car.StepOnce(Update / 2, rig.Body);
                rig.Body.Advance(Update / 2);
                rig.Body.RecordState();
            }
            rig.Body.Log = false;
            DynWords ended = new DynWords(Dyn(rig.Car));
            Case(
                "stop-motors-banking-inworldz",
                "rig car inworldz gravity=false deferred; BANKING_EFFICIENCY=0.5; BANKING_MIX=0; BANKING_TIMESCALE=2; "
                    + "LINEAR_MOTOR_DIRECTION=(0.4,0,0) (under the motor-height rule's 0.5 m/s); ANGULAR_MOTOR_DIRECTION=(0,0,1); "
                    + "Tilt(15,0); 3x StepUpdate(Update,1); StopMotors(); BeginUpdate(Update); 2x{StepOnce(Update/2);Advance;RecordState}",
                rig.Body.Logs,
                Final12(rig.Body),
                new[]
                {
                    "banked_before " + Fx(banked.BankingDirection) + " " + Fx(banked.BankingTargetVelocity),
                    "queued_after_call " + Fx(queued.BankingDirection) + " " + Fx(queued.BankingTargetVelocity),
                    "landed_banking " + Fx(landed.BankingDirection) + " " + Fx(landed.BankingTargetVelocity),
                    "landed_linear_decay " + Fx(landed.LinearDecayIndex),
                    "landed_angular_decay " + Fx(landed.AngularDecayIndex),
                    "landed_linear_target " + Fx3(landed.LinearTargetVelocity),
                    "landed_angular_target " + Fx3(landed.AngularTargetVelocity),
                    "landed_linear_direction " + Fx3(landed.LinearDirection),
                    "landed_angular_direction " + Fx3(landed.AngularDirection),
                    "landed_linear_motor_set " + (rig.Car.LinearMotorSet ? "1" : "0"),
                    "end_banking " + Fx(ended.BankingDirection) + " " + Fx(ended.BankingTargetVelocity),
                    "final_linear_x " + Fx(rig.Body.ViewLinearVelocity.X),
                });
        }

        // ---- 29-40. Q162 / P3.20c: the signed angular motor and its held value in
        // both behaviours, zero input and decay, the angular friction, InWorldz's
        // banking turn (the direction it asks for, its air fade, the roll flip
        // between Updates at two collision steps), the LimitRollOnly tenth of pitch
        // righting, and the cited parameter keys (VehicleController.cs 513-578). ----

        // ---- 29. A signed angular motor under Second Life's behaviour: the negative
        // yaw direction, the motor's own show words, and the rate the body takes. ----
        {
            var rig = new Rig(new VehicleSettings(), Vehicle.TYPE_CAR, gravity: false);
            rig.Car.ProcessVectorVehicleParam(Vehicle.ANGULAR_MOTOR_DIRECTION, new Vector3(0f, 0f, -0.5f));
            rig.Body.Log = true;
            for (int i = 0; i < 12; i++)
                rig.StepUpdate(Update, 1);
            rig.Body.Log = false;
            Case(
                "angular-motor-signed-sl",
                "rig car documented secondlife gravity=false; ANGULAR_MOTOR_DIRECTION=(0,0,-0.5); 12x StepUpdate(Update,1)",
                rig.Body.Logs,
                Final12(rig.Body),
                new[]
                {
                    "motor_param " + Fx3(rig.Car.GetVecParam(VehVectorParam.AngularMotorDirection)),
                    "direction_in_effect " + Fx3(InternalVec(rig.Car, "AngularMotorDirectionInEffect")),
                    "motor_age " + Fx(Internal(rig.Car, "AngularMotorAge")),
                    "target_z " + Fx(Dynamics(rig.Car).AngularTargetVelocity.Z),
                    "final_angular_z " + Fx(rig.Body.ViewAngularVelocity.Z),
                    "final_angular_length " + Fx(rig.Body.ViewAngularVelocity.Length()),
                });
        }

        // ---- 30. The same signed motor under InWorldz: the halcyon motor on its
        // 15 ms clock, the ramp's target held in the dynamics state. ----
        {
            var rig = new Rig(new VehicleSettings { Behaviour = VehicleBehaviour.InWorldz }, Vehicle.TYPE_CAR, gravity: false);
            rig.Car.ProcessVectorVehicleParam(Vehicle.ANGULAR_MOTOR_DIRECTION, new Vector3(0f, 0f, -0.5f));
            rig.Body.Log = true;
            for (int i = 0; i < 12; i++)
                rig.StepUpdate(Update, 1);
            rig.Body.Log = false;
            Case(
                "angular-motor-signed-inworldz",
                "rig car inworldz gravity=false; ANGULAR_MOTOR_DIRECTION=(0,0,-0.5); 12x StepUpdate(Update,1)",
                rig.Body.Logs,
                Final12(rig.Body),
                new[]
                {
                    "motor_param " + Fx3(rig.Car.GetVecParam(VehVectorParam.AngularMotorDirection)),
                    "direction_in_effect " + Fx3(InternalVec(rig.Car, "AngularMotorDirectionInEffect")),
                    "motor_age " + Fx(Internal(rig.Car, "AngularMotorAge")),
                    "target_z " + Fx(Dynamics(rig.Car).AngularTargetVelocity.Z),
                    "final_angular_z " + Fx(rig.Body.ViewAngularVelocity.Z),
                    "final_angular_length " + Fx(rig.Body.ViewAngularVelocity.Length()),
                });
        }

        // ---- 31. The held direction over the cap, Second Life: (9,0,-12) has the
        // 15 m length the 4 pi cap bounds, so it is scaled down with its direction
        // and sign kept; the script's vector is kept as the scaled one. ----
        {
            var rig = new Rig(new VehicleSettings(), Vehicle.TYPE_CAR, gravity: false);
            rig.Car.ProcessVectorVehicleParam(Vehicle.ANGULAR_MOTOR_DIRECTION, new Vector3(9f, 0f, -12f));
            rig.Body.Log = true;
            for (int i = 0; i < 3; i++)
                rig.StepUpdate(Update, 1);
            rig.Body.Log = false;
            Case(
                "angular-motor-held-sl",
                "rig car documented secondlife gravity=false; ANGULAR_MOTOR_DIRECTION=(9,0,-12) (length 15 over the 4 pi cap, scaled keeping direction); 3x StepUpdate(Update,1)",
                rig.Body.Logs,
                Final12(rig.Body),
                new[]
                {
                    "motor_param " + Fx3(rig.Car.GetVecParam(VehVectorParam.AngularMotorDirection)),
                    "direction_in_effect " + Fx3(InternalVec(rig.Car, "AngularMotorDirectionInEffect")),
                    "motor_age " + Fx(Internal(rig.Car, "AngularMotorAge")),
                    "final_angular_z " + Fx(rig.Body.ViewAngularVelocity.Z),
                    "final_angular_length " + Fx(rig.Body.ViewAngularVelocity.Length()),
                });
        }

        // ---- 32. The held direction over the cap, InWorldz: each axis is held on
        // its own ((20,0,-20) to +-4 pi, the diagonal past the cap), and the angular
        // rate limiter scales the direction by the deflection settings at the set
        // (0.0156 s and efficiency 1 give a share under the 0.1 floor). ----
        {
            var held = new Rig(new VehicleSettings { Behaviour = VehicleBehaviour.InWorldz }, Vehicle.TYPE_CAR, gravity: false);
            held.Car.ProcessVectorVehicleParam(Vehicle.ANGULAR_MOTOR_DIRECTION, new Vector3(20f, 0f, -20f));
            held.Body.Log = true;
            for (int i = 0; i < 3; i++)
                held.StepUpdate(Update, 1);
            held.Body.Log = false;
            var limited = new Rig(new VehicleSettings { Behaviour = VehicleBehaviour.InWorldz }, Vehicle.TYPE_CAR, gravity: false);
            limited.Car.ProcessFloatVehicleParam(Vehicle.ANGULAR_DEFLECTION_EFFICIENCY, 1f);
            limited.Car.ProcessFloatVehicleParam(Vehicle.ANGULAR_DEFLECTION_TIMESCALE, 0.0156f);
            limited.Car.ProcessVectorVehicleParam(Vehicle.ANGULAR_MOTOR_DIRECTION, new Vector3(0f, 0f, -0.6f));
            Case(
                "angular-motor-held-inworldz",
                "rig car inworldz gravity=false; held rig ANGULAR_MOTOR_DIRECTION=(20,0,-20) (each axis under the 4 pi cap is kept as set), 3x StepUpdate(Update,1); "
                    + "limited rig ANGULAR_DEFLECTION_EFFICIENCY=1, ANGULAR_DEFLECTION_TIMESCALE=0.0156, then ANGULAR_MOTOR_DIRECTION=(0,0,-0.6): "
                    + "the rate limiter scales by max((0.0156+0.001)/(1+0.00001), 0.1) at the set",
                held.Body.Logs,
                Final12(held.Body),
                new[]
                {
                    "motor_param " + Fx3(held.Car.GetVecParam(VehVectorParam.AngularMotorDirection)),
                    "direction_in_effect " + Fx3(InternalVec(held.Car, "AngularMotorDirectionInEffect")),
                    "final_angular_z " + Fx(held.Body.ViewAngularVelocity.Z),
                    "final_angular_length " + Fx(held.Body.ViewAngularVelocity.Length()),
                    "limited_motor_param " + Fx3(limited.Car.GetVecParam(VehVectorParam.AngularMotorDirection)),
                    "limited_direction_in_effect " + Fx3(InternalVec(limited.Car, "AngularMotorDirectionInEffect")),
                    "limited_deflection_eff " + Fx(limited.Car.GetFloatParam(VehFloatParam.AngularDeflectionEfficiency)),
                    "limited_deflection_ts " + Fx(limited.Car.GetFloatParam(VehFloatParam.AngularDeflectionTimescale)),
                });
        }

        // ---- 33. Zero input and decay under InWorldz: the motor spins up, the
        // direction is zeroed (the grip restarts, the target is not scaled while the
        // clock is under the engaged threshold), and the ramp runs the velocity back
        // toward zero on the decaying grip. ----
        {
            var rig = new Rig(new VehicleSettings { Behaviour = VehicleBehaviour.InWorldz }, Vehicle.TYPE_CAR, gravity: false);
            rig.Car.ProcessVectorVehicleParam(Vehicle.ANGULAR_MOTOR_DIRECTION, new Vector3(0f, 0f, 0.6f));
            rig.Body.Log = true;
            for (int i = 0; i < 5; i++)
                rig.StepUpdate(Update, 1);
            float ageAfterSpin = Internal(rig.Car, "AngularMotorAge");
            float targetAfterSpin = Dynamics(rig.Car).AngularTargetVelocity.Z;
            float zAfterSpin = rig.Body.ViewAngularVelocity.Z;
            rig.Car.ProcessVectorVehicleParam(Vehicle.ANGULAR_MOTOR_DIRECTION, new Vector3(0f, 0f, 0f));
            for (int i = 0; i < 10; i++)
                rig.StepUpdate(Update, 1);
            rig.Body.Log = false;
            Case(
                "angular-motor-zero-inworldz",
                "rig car inworldz gravity=false; ANGULAR_MOTOR_DIRECTION=(0,0,0.6); 5x StepUpdate(Update,1); "
                    + "ANGULAR_MOTOR_DIRECTION=(0,0,0) (zero input); 10x StepUpdate(Update,1)",
                rig.Body.Logs,
                Final12(rig.Body),
                new[]
                {
                    "age_after_spin " + Fx(ageAfterSpin),
                    "target_z_after_spin " + Fx(targetAfterSpin),
                    "angular_z_after_spin " + Fx(zAfterSpin),
                    "motor_param " + Fx3(rig.Car.GetVecParam(VehVectorParam.AngularMotorDirection)),
                    "direction_in_effect " + Fx3(InternalVec(rig.Car, "AngularMotorDirectionInEffect")),
                    "age_after_zero " + Fx(Internal(rig.Car, "AngularMotorAge")),
                    "target_z_after_zero " + Fx(Dynamics(rig.Car).AngularTargetVelocity.Z),
                    "final_angular_z " + Fx(rig.Body.ViewAngularVelocity.Z),
                });
        }

        // ---- 34. The same zero input and decay under Second Life's behaviour: the
        // documented motor step decays the velocity toward the zeroed direction. ----
        {
            var rig = new Rig(new VehicleSettings(), Vehicle.TYPE_CAR, gravity: false);
            rig.Car.ProcessVectorVehicleParam(Vehicle.ANGULAR_MOTOR_DIRECTION, new Vector3(0f, 0f, 0.5f));
            rig.Body.Log = true;
            for (int i = 0; i < 5; i++)
                rig.StepUpdate(Update, 1);
            float ageAfterSpin = Internal(rig.Car, "AngularMotorAge");
            float zAfterSpin = rig.Body.ViewAngularVelocity.Z;
            rig.Car.ProcessVectorVehicleParam(Vehicle.ANGULAR_MOTOR_DIRECTION, new Vector3(0f, 0f, 0f));
            for (int i = 0; i < 10; i++)
                rig.StepUpdate(Update, 1);
            rig.Body.Log = false;
            Case(
                "angular-motor-zero-sl",
                "rig car documented secondlife gravity=false; ANGULAR_MOTOR_DIRECTION=(0,0,0.5); 5x StepUpdate(Update,1); "
                    + "ANGULAR_MOTOR_DIRECTION=(0,0,0) (zero input); 10x StepUpdate(Update,1)",
                rig.Body.Logs,
                Final12(rig.Body),
                new[]
                {
                    "age_after_spin " + Fx(ageAfterSpin),
                    "angular_z_after_spin " + Fx(zAfterSpin),
                    "motor_param " + Fx3(rig.Car.GetVecParam(VehVectorParam.AngularMotorDirection)),
                    "direction_in_effect " + Fx3(InternalVec(rig.Car, "AngularMotorDirectionInEffect")),
                    "age_after_zero " + Fx(Internal(rig.Car, "AngularMotorAge")),
                    "final_angular_z " + Fx(rig.Body.ViewAngularVelocity.Z),
                });
        }

        // ---- 35. The angular friction's decay: with no motor set (its clock past
        // any decay) the friction alone takes the velocity's share each step; with
        // the motor pulling, InWorldz adds the friction change on top and the
        // friction does not hold the motor down. ----
        {
            var coast = new Rig(new VehicleSettings { Behaviour = VehicleBehaviour.InWorldz }, Vehicle.TYPE_CAR, gravity: false);
            coast.Car.ProcessVectorVehicleParam(Vehicle.ANGULAR_FRICTION_TIMESCALE, new Vector3(0.3f, 0.3f, 0.3f));
            coast.Body.AngularVelocity = new Vector3(0f, 0f, 0.8f);
            coast.Body.Log = true;
            for (int i = 0; i < 12; i++)
                coast.StepUpdate(Update, 1);
            coast.Body.Log = false;
            var driven = new Rig(new VehicleSettings { Behaviour = VehicleBehaviour.InWorldz }, Vehicle.TYPE_CAR, gravity: false);
            driven.Car.ProcessVectorVehicleParam(Vehicle.ANGULAR_FRICTION_TIMESCALE, new Vector3(0.3f, 0.3f, 0.3f));
            driven.Car.ProcessVectorVehicleParam(Vehicle.ANGULAR_MOTOR_DIRECTION, new Vector3(0f, 0f, 0.6f));
            driven.Body.Log = true;
            for (int i = 0; i < 12; i++)
                driven.StepUpdate(Update, 1);
            driven.Body.Log = false;
            Case(
                "angular-friction-decay-inworldz",
                "rig car inworldz gravity=false ANGULAR_FRICTION_TIMESCALE=(0.3,0.3,0.3); coast rig engine-side angular=(0,0,0.8), no motor, 12x StepUpdate(Update,1); "
                    + "driven rig the same friction with ANGULAR_MOTOR_DIRECTION=(0,0,0.6), 12x StepUpdate(Update,1)",
                coast.Body.Logs,
                Final12(coast.Body),
                new[]
                {
                    "friction_ts " + Fx3(coast.Car.GetVecParam(VehVectorParam.AngularFrictionTimescale)),
                    "coast_angular_z " + Fx(coast.Body.ViewAngularVelocity.Z),
                    "driven_angular_z " + Fx(driven.Body.ViewAngularVelocity.Z),
                    "driven_target_z " + Fx(Dynamics(driven.Car).AngularTargetVelocity.Z),
                    "driven_motor_age " + Fx(Internal(driven.Car, "AngularMotorAge")),
                });
        }

        // ---- 36. InWorldz's banking: the roll asks for a yaw rate (BankingDirection),
        // and the banking turn motor ramps the body's yaw toward it on Halcyon's
        // clock, a tenth of the step at a time, from rest. ----
        {
            var rig = new Rig(new VehicleSettings { Behaviour = VehicleBehaviour.InWorldz }, Vehicle.TYPE_CAR, gravity: false);
            rig.Car.ProcessFloatVehicleParam(Vehicle.BANKING_EFFICIENCY, 0.5f);
            rig.Car.ProcessFloatVehicleParam(Vehicle.BANKING_MIX, 0f);
            rig.Car.ProcessFloatVehicleParam(Vehicle.BANKING_TIMESCALE, 0.5f);
            rig.Tilt(20, 0);
            rig.Body.Log = true;
            for (int i = 0; i < 12; i++)
                rig.StepUpdate(Update, 1);
            rig.Body.Log = false;
            Case(
                "banking-inworldz",
                "rig car inworldz gravity=false; BANKING_EFFICIENCY=0.5; BANKING_MIX=0; BANKING_TIMESCALE=0.5; Tilt(20,0) roll; 12x StepUpdate(Update,1)",
                rig.Body.Logs,
                Final12(rig.Body),
                new[]
                {
                    "banking_efficiency " + Fx(rig.Car.GetFloatParam(VehFloatParam.BankingEfficiency)),
                    "banking_azimuth " + Fx(rig.Car.GetFloatParam(VehFloatParam.BankingAzimuth)),
                    "banking_direction " + Fx(Dynamics(rig.Car).BankingDirection),
                    "banking_target_velocity " + Fx(Dynamics(rig.Car).BankingTargetVelocity),
                    "final_angular_z " + Fx(rig.Body.ViewAngularVelocity.Z),
                    "final_angular_length " + Fx(rig.Body.ViewAngularVelocity.Length()),
                });
        }

        // ---- 37. The banking command order and its cadence: LIMIT_MOTOR_UP back on,
        // the strength fades with the time in the air, which accumulates in every
        // collision step (two per Update here); the roll flips between Updates, and
        // the motor's clock reads the direction the same StepCore set. ----
        {
            var rig = new Rig(new VehicleSettings { Behaviour = VehicleBehaviour.InWorldz }, Vehicle.TYPE_CAR, gravity: false);
            rig.Car.ProcessVehicleFlags(64, false);   // LIMIT_MOTOR_UP: the banking strength fades in the air
            rig.Car.ProcessFloatVehicleParam(Vehicle.BANKING_EFFICIENCY, 0.5f);
            rig.Car.ProcessFloatVehicleParam(Vehicle.BANKING_MIX, 0f);
            rig.Car.ProcessFloatVehicleParam(Vehicle.BANKING_TIMESCALE, 0.5f);
            rig.Tilt(20, 0);
            rig.Body.Log = true;
            for (int i = 0; i < 4; i++)
                rig.StepUpdate(Update, 1);
            float directionBeforeFlip = Dynamics(rig.Car).BankingDirection;
            rig.Tilt(-20, 0);
            for (int i = 0; i < 4; i++)
                rig.StepUpdate(Update, 2);
            rig.Body.Log = false;
            Case(
                "banking-order-inworldz",
                "rig car inworldz gravity=false; LIMIT_MOTOR_UP set; BANKING_EFFICIENCY=0.5; BANKING_MIX=0; BANKING_TIMESCALE=0.5; Tilt(20,0); "
                    + "4x StepUpdate(Update,1); Tilt(-20,0) (the roll flips between Updates); 4x StepUpdate(Update,2)",
                rig.Body.Logs,
                Final12(rig.Body),
                new[]
                {
                    "direction_before_flip " + Fx(directionBeforeFlip),
                    "banking_direction " + Fx(Dynamics(rig.Car).BankingDirection),
                    "banking_target_velocity " + Fx(Dynamics(rig.Car).BankingTargetVelocity),
                    "final_angular_z " + Fx(rig.Body.ViewAngularVelocity.Z),
                    "final_angular_length " + Fx(rig.Body.ViewAngularVelocity.Length()),
                });
        }

        // ---- 38. The LimitRollOnly tenth: the same pitch of 15 degrees nose down,
        // the car keeps a tenth of the pitch righting under the flag, the whole of
        // it without the flag, and an airplane keeps none of it. ----
        {
            var tenth = new Rig(new VehicleSettings { Behaviour = VehicleBehaviour.InWorldz }, Vehicle.TYPE_CAR, gravity: false);
            tenth.Car.ProcessFloatVehicleParam(Vehicle.VERTICAL_ATTRACTION_EFFICIENCY, 0.6f);
            tenth.Car.ProcessFloatVehicleParam(Vehicle.VERTICAL_ATTRACTION_TIMESCALE, 2f);
            tenth.Tilt(0, 15);
            var full = new Rig(new VehicleSettings { Behaviour = VehicleBehaviour.InWorldz }, Vehicle.TYPE_CAR, gravity: false);
            full.Car.ProcessVehicleFlags(2, true);   // LIMIT_ROLL_ONLY off
            full.Car.ProcessFloatVehicleParam(Vehicle.VERTICAL_ATTRACTION_EFFICIENCY, 0.6f);
            full.Car.ProcessFloatVehicleParam(Vehicle.VERTICAL_ATTRACTION_TIMESCALE, 2f);
            full.Tilt(0, 15);
            var plane = new Rig(new VehicleSettings { Behaviour = VehicleBehaviour.InWorldz }, Vehicle.TYPE_AIRPLANE, gravity: false);
            plane.Car.ProcessFloatVehicleParam(Vehicle.VERTICAL_ATTRACTION_EFFICIENCY, 0.6f);
            plane.Car.ProcessFloatVehicleParam(Vehicle.VERTICAL_ATTRACTION_TIMESCALE, 2f);
            plane.Tilt(0, 15);
            tenth.Body.Log = true;
            for (int i = 0; i < 8; i++)
            {
                tenth.StepUpdate(Update, 1);
                full.StepUpdate(Update, 1);
                plane.StepUpdate(Update, 1);
            }
            tenth.Body.Log = false;
            Case(
                "rollonly-pitch-tenth-inworldz",
                "rig car inworldz gravity=false with the preset's LIMIT_ROLL_ONLY, VERTICAL_ATTRACTION_EFFICIENCY=0.6, VERTICAL_ATTRACTION_TIMESCALE=2, "
                    + "Tilt(0,15) nose down, 8x StepUpdate(Update,1); the same rig with LIMIT_ROLL_ONLY removed; the same rig TYPE_AIRPLANE (TorqueWorldZ|LimitRollOnly)",
                tenth.Body.Logs,
                Final12(tenth.Body),
                new[]
                {
                    "tenth_angular_y " + Fx(tenth.Body.ViewAngularVelocity.Y),
                    "full_angular_y " + Fx(full.Body.ViewAngularVelocity.Y),
                    "airplane_angular_y " + Fx(plane.Body.ViewAngularVelocity.Y),
                    "tenth_angular_length " + Fx(tenth.Body.ViewAngularVelocity.Length()),
                    "full_angular_length " + Fx(full.Body.ViewAngularVelocity.Length()),
                    "tenth_flags " + FlagsOf(tenth.Car).ToString("X8", CultureInfo.InvariantCulture),
                    "full_flags " + FlagsOf(full.Car).ToString("X8", CultureInfo.InvariantCulture),
                    "airplane_flags " + FlagsOf(plane.Car).ToString("X8", CultureInfo.InvariantCulture),
                });
        }

        // ---- 39. Banking's zero input and off configurations: efficiency 0, the
        // timescale at the 500 s off value, and the roll under the pi/128 threshold
        // all leave the yaw alone; a roll just over the threshold asks for a rate,
        // and the banking turn's own stiction and dead-band show in the yaw it gets. ----
        {
            var zeroEff = new Rig(new VehicleSettings { Behaviour = VehicleBehaviour.InWorldz }, Vehicle.TYPE_CAR, gravity: false);
            zeroEff.Tilt(20, 0);
            var offTs = new Rig(new VehicleSettings { Behaviour = VehicleBehaviour.InWorldz }, Vehicle.TYPE_CAR, gravity: false);
            offTs.Car.ProcessFloatVehicleParam(Vehicle.BANKING_EFFICIENCY, 0.5f);
            offTs.Car.ProcessFloatVehicleParam(Vehicle.BANKING_TIMESCALE, 500f);
            offTs.Tilt(20, 0);
            var under = new Rig(new VehicleSettings { Behaviour = VehicleBehaviour.InWorldz }, Vehicle.TYPE_CAR, gravity: false);
            under.Car.ProcessFloatVehicleParam(Vehicle.BANKING_EFFICIENCY, 0.5f);
            under.Car.ProcessFloatVehicleParam(Vehicle.BANKING_TIMESCALE, 0.5f);
            under.Tilt(1, 0);
            var over = new Rig(new VehicleSettings { Behaviour = VehicleBehaviour.InWorldz }, Vehicle.TYPE_CAR, gravity: false);
            over.Car.ProcessFloatVehicleParam(Vehicle.BANKING_EFFICIENCY, 0.5f);
            over.Car.ProcessFloatVehicleParam(Vehicle.BANKING_TIMESCALE, 0.5f);
            over.Tilt(1.5, 0);
            zeroEff.Body.Log = true;
            for (int i = 0; i < 6; i++)
            {
                zeroEff.StepUpdate(Update, 1);
                offTs.StepUpdate(Update, 1);
                under.StepUpdate(Update, 1);
                over.StepUpdate(Update, 1);
            }
            zeroEff.Body.Log = false;
            Case(
                "banking-zero-and-off-inworldz",
                "rig car inworldz gravity=false; A BANKING_EFFICIENCY=0 (the rig's own) Tilt(20,0); B BANKING_EFFICIENCY=0.5 BANKING_TIMESCALE=500 Tilt(20,0); "
                    + "C BANKING_EFFICIENCY=0.5 BANKING_TIMESCALE=0.5 Tilt(1,0) (sin 1 degree under the pi/128 threshold); "
                    + "D the same Tilt(1.5,0) (over it); 6x StepUpdate(Update,1) each",
                zeroEff.Body.Logs,
                Final12(zeroEff.Body),
                new[]
                {
                    "zero_eff_direction " + Fx(Dynamics(zeroEff.Car).BankingDirection),
                    "off_timescale_direction " + Fx(Dynamics(offTs.Car).BankingDirection),
                    "under_threshold_direction " + Fx(Dynamics(under.Car).BankingDirection),
                    "over_threshold_direction " + Fx(Dynamics(over.Car).BankingDirection),
                    "zero_eff_angular_z " + Fx(zeroEff.Body.ViewAngularVelocity.Z),
                    "off_timescale_angular_z " + Fx(offTs.Body.ViewAngularVelocity.Z),
                    "under_threshold_angular_z " + Fx(under.Body.ViewAngularVelocity.Z),
                    "over_threshold_angular_z " + Fx(over.Body.ViewAngularVelocity.Z),
                    "over_threshold_target " + Fx(Dynamics(over.Car).BankingTargetVelocity),
                    "off_timescale_param " + Fx(offTs.Car.GetFloatParam(VehFloatParam.BankingTimescale)),
                });
        }

        // ---- 40. The cited parameter keys (VehicleController.cs 513-578) under
        // InWorldz: an out-of-range value is clamped, a non-finite one is ignored and
        // the stored value stands, a zero is stored as the range allows; the motor
        // direction set as a float routes to the motor (the logged KeepAwake) and a
        // non-finite component leaves the stored vector. ----
        {
            var rig = new Rig(new VehicleSettings { Behaviour = VehicleBehaviour.InWorldz }, Vehicle.TYPE_CAR, gravity: false);
            rig.Body.Log = true;
            rig.Car.ProcessFloatVehicleParam(Vehicle.ANGULAR_MOTOR_DIRECTION, 0.5f);
            rig.Car.ProcessVectorVehicleParam(Vehicle.ANGULAR_MOTOR_DIRECTION, new Vector3(float.NaN, 0f, 0f));
            rig.Car.ProcessFloatVehicleParam(Vehicle.ANGULAR_DEFLECTION_EFFICIENCY, 5f);
            float defEff = rig.Car.GetFloatParam(VehFloatParam.AngularDeflectionEfficiency);
            rig.Car.ProcessFloatVehicleParam(Vehicle.ANGULAR_DEFLECTION_EFFICIENCY, float.NaN);
            float defEffNan = rig.Car.GetFloatParam(VehFloatParam.AngularDeflectionEfficiency);
            rig.Car.ProcessFloatVehicleParam(Vehicle.ANGULAR_DEFLECTION_TIMESCALE, 0f);
            float defTsFloor = rig.Car.GetFloatParam(VehFloatParam.AngularDeflectionTimescale);
            rig.Car.ProcessFloatVehicleParam(Vehicle.ANGULAR_DEFLECTION_TIMESCALE, 5000f);
            float defTs = rig.Car.GetFloatParam(VehFloatParam.AngularDeflectionTimescale);
            rig.Car.ProcessFloatVehicleParam(Vehicle.ANGULAR_MOTOR_TIMESCALE, 0f);
            Vector3 motorTsFloor = rig.Car.GetVecParam(VehVectorParam.AngularMotorTimescale);
            rig.Car.ProcessFloatVehicleParam(Vehicle.ANGULAR_MOTOR_DECAY_TIMESCALE, -1f);
            Vector3 decayFloor = rig.Car.GetVecParam(VehVectorParam.AngularMotorDecayTimescale);
            rig.Car.ProcessFloatVehicleParam(Vehicle.ANGULAR_MOTOR_DECAY_TIMESCALE, 2000f);
            Vector3 decayCeil = rig.Car.GetVecParam(VehVectorParam.AngularMotorDecayTimescale);
            rig.Car.ProcessFloatVehicleParam(Vehicle.ANGULAR_MOTOR_DECAY_TIMESCALE, float.PositiveInfinity);
            Vector3 decayInf = rig.Car.GetVecParam(VehVectorParam.AngularMotorDecayTimescale);
            rig.Car.ProcessFloatVehicleParam(Vehicle.BANKING_EFFICIENCY, -2f);
            float bankEffClamped = rig.Car.GetFloatParam(VehFloatParam.BankingEfficiency);
            rig.Car.ProcessFloatVehicleParam(Vehicle.BANKING_EFFICIENCY, 0f);
            float bankEffZero = rig.Car.GetFloatParam(VehFloatParam.BankingEfficiency);
            rig.Car.ProcessFloatVehicleParam(Vehicle.BANKING_MIX, 2f);
            float bankMixClamped = rig.Car.GetFloatParam(VehFloatParam.BankingMix);
            rig.Car.ProcessFloatVehicleParam(Vehicle.BANKING_MIX, 0f);
            float bankMixZero = rig.Car.GetFloatParam(VehFloatParam.BankingMix);
            rig.Car.ProcessFloatVehicleParam(Vehicle.BANKING_TIMESCALE, 0f);
            float bankTsFloor = rig.Car.GetFloatParam(VehFloatParam.BankingTimescale);
            rig.Car.ProcessFloatVehicleParam(Vehicle.BANKING_AZIMUTH, 0.001f);
            float bankAzFloor = rig.Car.GetFloatParam(VehFloatParam.BankingAzimuth);
            rig.Car.ProcessFloatVehicleParam(Vehicle.BANKING_AZIMUTH, 7f);
            float bankAz = rig.Car.GetFloatParam(VehFloatParam.BankingAzimuth);
            rig.Car.ProcessFloatVehicleParam(Vehicle.INVERTED_BANKING_MODIFIER, 11f);
            float invBank = rig.Car.GetFloatParam(VehFloatParam.InvertedBankingModifier);
            rig.Car.ProcessFloatVehicleParam(Vehicle.INVERTED_BANKING_MODIFIER, float.NaN);
            float invBankNan = rig.Car.GetFloatParam(VehFloatParam.InvertedBankingModifier);
            rig.Body.Log = false;
            Case(
                "angular-banking-param-clamps",
                "rig car inworldz gravity=false, no steps: float codes set in order ANGULAR_MOTOR_DIRECTION=0.5 (routed to the motor), "
                    + "ANGULAR_MOTOR_DIRECTION vector (NaN,0,0) ignored, ANGULAR_DEFLECTION_EFFICIENCY 5 then NaN, ANGULAR_DEFLECTION_TIMESCALE 0 then 5000, "
                    + "ANGULAR_MOTOR_TIMESCALE 0, ANGULAR_MOTOR_DECAY_TIMESCALE -1 then 2000 then +inf, BANKING_EFFICIENCY -2 then 0, BANKING_MIX 2 then 0, "
                    + "BANKING_TIMESCALE 0, BANKING_AZIMUTH 0.001 then 7, INVERTED_BANKING_MODIFIER 11 then NaN; each read back",
                rig.Body.Logs,
                Final12(rig.Body),
                new[]
                {
                    "motor_param " + Fx3(rig.Car.GetVecParam(VehVectorParam.AngularMotorDirection)),
                    "direction_in_effect " + Fx3(InternalVec(rig.Car, "AngularMotorDirectionInEffect")),
                    "ang_def_eff " + Fx(defEff),
                    "ang_def_eff_nan " + Fx(defEffNan),
                    "ang_def_ts_floor " + Fx(defTsFloor),
                    "ang_def_ts " + Fx(defTs),
                    "ang_motor_ts_floor " + Fx3(motorTsFloor),
                    "ang_motor_decay_floor " + Fx3(decayFloor),
                    "ang_motor_decay " + Fx3(decayCeil),
                    "ang_motor_decay_inf " + Fx3(decayInf),
                    "bank_eff " + Fx(bankEffClamped),
                    "bank_eff_zero " + Fx(bankEffZero),
                    "bank_mix " + Fx(bankMixClamped),
                    "bank_mix_zero " + Fx(bankMixZero),
                    "bank_ts_floor " + Fx(bankTsFloor),
                    "bank_az_floor " + Fx(bankAzFloor),
                    "bank_az " + Fx(bankAz),
                    "inv_bank " + Fx(invBank),
                    "inv_bank_nan " + Fx(invBankNan),
                });
        }

        // ---- 41-44. Q164 / P3.21b: the vertical attractor's two perturbations
        // over the stock recording's own window. The harness's attract-roll and
        // attract-pitch scenarios (Harness.cs 1031-1046) tilt a balloon box 30
        // degrees at 2 s and let the attractor alone right it; the stock recording
        // runs them under the shipped section (InWorldz, the legacy preset set,
        // whose balloon carries the attractor at 4 s / 0.5 and buoyancy 1). Each
        // case here is that perturbation on the controller channel: the balloon
        // rig with the scenario's effective values restored through the
        // controller's own processors, the 30 degree tilt of the scenario's own
        // axis, and the recording's own 30 s at the channel's Update - the exact
        // corrective commands are the access log, the bounded integrated return's
        // steps are the trace. Cases 41-42 are the mode the row proves (InWorldz,
        // Halcyon's law: the push, the damping share, the strength and its
        // escalation, the dormancy and the let-go); cases 43-44 are the switch's
        // other side (Second Life, the documented spring), the same tilt and the
        // same effective parameters, so the two access logs differ by the law
        // alone. ----
        foreach ((string suffix, VehicleBehaviour behaviour, bool inworldz) in new[]
        {
            ("inworldz", VehicleBehaviour.InWorldz, true),
            ("secondlife", VehicleBehaviour.SecondLife, false),
        })
        {
            foreach ((string axis, double roll, double pitch) in new[]
            {
                ("roll", 30.0, 0.0),
                ("pitch", 0.0, 30.0),
            })
            {
                var rig = new Rig(
                    new VehicleSettings { Behaviour = behaviour, Presets = VehiclePresetSet.Legacy },
                    Vehicle.TYPE_BALLOON,
                    gravity: false);
                // The rig's constructor holds the attractor off and the buoyancy
                // at zero, which are the values every earlier case ran on; the
                // scenario's balloon carries the legacy preset's, so the case
                // restores the scenario's effective three through the same
                // processors the scenario's own calls went through.
                rig.Car.ProcessFloatVehicleParam(Vehicle.VERTICAL_ATTRACTION_TIMESCALE, 4f);
                rig.Car.ProcessFloatVehicleParam(Vehicle.VERTICAL_ATTRACTION_EFFICIENCY, 0.5f);
                rig.Car.ProcessFloatVehicleParam(Vehicle.BUOYANCY, 1f);
                rig.Tilt(roll, pitch);
                rig.Body.Log = true;
                for (int i = 0; i < 1350; i++)
                    rig.StepUpdate(Update, 1);
                rig.Body.Log = false;
                var shows = new System.Collections.Generic.List<string>
                {
                    "final_up_z " + Fx((Vector3.UnitZ * rig.Body.ViewOrientation).Z),
                    "final_angular_x " + Fx(rig.Body.ViewAngularVelocity.X),
                    "final_angular_y " + Fx(rig.Body.ViewAngularVelocity.Y),
                    "final_angular_z " + Fx(rig.Body.ViewAngularVelocity.Z),
                    "final_angular_length " + Fx(rig.Body.ViewAngularVelocity.Length()),
                    "final_linear_length " + Fx(rig.Body.ViewLinearVelocity.Length()),
                };
                if (inworldz)
                {
                    // Halcyon's law carries its own state between steps: the
                    // strength factor's escalation, the dormancy clock and the
                    // tilt the dormancy compares with.
                    VehicleDynamicsState d = Dynamics(rig.Car);
                    shows.Add("escalation " + Fx(d.VerticalForceAdjust));
                    shows.Add("quiet_time " + Fx(d.AttractorQuietTime));
                    shows.Add("last_vertical_angle " + Fx(d.LastVerticalAngle));
                }
                Case(
                    "attract-" + axis + "-" + suffix,
                    "rig balloon " + suffix + " legacy presets gravity=false; VERTICAL_ATTRACTION_TIMESCALE=4; "
                        + "VERTICAL_ATTRACTION_EFFICIENCY=0.5; BUOYANCY=1; Tilt(" + roll.ToString(CultureInfo.InvariantCulture) + ","
                        + pitch.ToString(CultureInfo.InvariantCulture) + "); 1350x StepUpdate(Update,1)",
                    rig.Body.Logs,
                    Final12(rig.Body),
                    shows);
            }
        }

        text.Append("digest ").Append(Convert.ToHexString(digest.GetHashAndReset())).Append('\n');
        return text.ToString();
    }

    // The pin's own running car (VehicleStateQueueTests.cs 23-31): a documented car
    // with both motor directions set and two collision steps run, so the motors
    // are set and running when the case starts.
    static Rig RunningCar(bool defer)
    {
        var rig = new Rig(new VehicleSettings(), Vehicle.TYPE_CAR, gravity: false);
        rig.Car.DeferStateChanges = defer;
        rig.Car.ProcessVectorVehicleParam(Vehicle.LINEAR_MOTOR_DIRECTION, new Vector3(8f, 0f, 0f));
        rig.Car.ProcessVectorVehicleParam(Vehicle.ANGULAR_MOTOR_DIRECTION, new Vector3(0f, 0f, 1f));
        rig.StepUpdate(Update, 2);
        return rig;
    }

    // VehicleDynamicsState is a class: Dyn hands out the controller's live state,
    // and a show array is built after the sequence runs, so a word read from the
    // live state at show time would be read at the end of the sequence - after a
    // later Update landed a queued stop, for instance - instead of at the moment
    // the show names. DynWords copies the words at the moment it is made; its
    // field names are the state's, so the shows read the names they always read.
    readonly struct DynWords
    {
        internal readonly float LinearDecayIndex;
        internal readonly float AngularDecayIndex;
        internal readonly Vector3 LinearDirection;
        internal readonly Vector3 AngularDirection;
        internal readonly Vector3 LinearTargetVelocity;
        internal readonly Vector3 AngularTargetVelocity;
        internal readonly float BankingDirection;
        internal readonly float BankingTargetVelocity;
        internal readonly Vector3 TargetLinearDelta;
        internal readonly Vector3 TargetAngularDelta;

        internal DynWords(VehicleDynamicsState d)
        {
            LinearDecayIndex = d.LinearDecayIndex;
            AngularDecayIndex = d.AngularDecayIndex;
            LinearDirection = d.LinearDirection;
            AngularDirection = d.AngularDirection;
            LinearTargetVelocity = d.LinearTargetVelocity;
            AngularTargetVelocity = d.AngularTargetVelocity;
            BankingDirection = d.BankingDirection;
            BankingTargetVelocity = d.BankingTargetVelocity;
            TargetLinearDelta = d.TargetLinearDelta;
            TargetAngularDelta = d.TargetAngularDelta;
        }
    }

    // The controller's live dynamics words. _props is private, as FlagsOf reads it;
    // Dynamics and its fields are public.
    internal static VehicleDynamicsState Dyn(VehicleController car)
    {
        FieldInfo props = typeof(VehicleController).GetField("_props", BindingFlags.Instance | BindingFlags.NonPublic)
            ?? throw new InvalidOperationException("missing _props");
        object value = props.GetValue(car)!;
        FieldInfo dynamics = value.GetType().GetField("Dynamics")
            ?? throw new InvalidOperationException("missing Dynamics");
        return (VehicleDynamicsState)dynamics.GetValue(value)!;
    }

    // An internal bool property (AngularMotorSet), read as Internal reads a float one.
    internal static bool InternalBool(VehicleController car, string name)
    {
        PropertyInfo p = car.GetType().GetProperty(name, BindingFlags.Instance | BindingFlags.NonPublic | BindingFlags.Public)
            ?? throw new InvalidOperationException("missing " + name);
        return (bool)p.GetValue(car)!;
    }

    // A motor's running state as a show: present, then the age, direction and
    // target as bits; absent as a single 0.
    internal static string Running(MotorRunningState? state)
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

    // The hover target the controller itself computes, read by reflection the same
    // way (Q163 / P3.21a): `HoverTarget(out targetZ, out upOnly)` is private, and a
    // recorded target the Rust replay compares against its own is the pin's choice of
    // height, not a transcription of the rule that picks it. Called with the body's
    // log off, so the read adds nothing to the access log.
    static (bool On, float Target, bool UpOnly) HoverTargetOf(VehicleController car)
    {
        MethodInfo method = typeof(VehicleController).GetMethod(
            "HoverTarget", BindingFlags.Instance | BindingFlags.NonPublic)
            ?? throw new InvalidOperationException("missing HoverTarget");
        object[] args = new object[] { 0f, false };
        bool on = (bool)method.Invoke(car, args)!;
        return (on, (float)args[0], (bool)args[1]);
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

    // An internal Vector3 property (AngularMotorDirectionInEffect), read the way
    // Internal reads the internal floats.
    static Vector3 InternalVec(object target, string name)
    {
        PropertyInfo p = target.GetType().GetProperty(name, BindingFlags.Instance | BindingFlags.NonPublic | BindingFlags.Public)
            ?? throw new InvalidOperationException("missing " + name);
        return (Vector3)p.GetValue(target)!;
    }

    // The live dynamics state the Q162 shows read (the banking direction and target,
    // the motor's target and clock): _props is private and this assembly is not on
    // the pin's InternalsVisibleTo list, so it goes through reflection, as FlagsOf
    // does. _sp.Dynamics is the one shared object.
    static VehicleDynamicsState Dynamics(VehicleController car)
    {
        FieldInfo props = typeof(VehicleController).GetField("_props", BindingFlags.Instance | BindingFlags.NonPublic)
            ?? throw new InvalidOperationException("missing _props");
        object value = props.GetValue(car)!;
        FieldInfo dyn = value.GetType().GetField("Dynamics")
            ?? throw new InvalidOperationException("missing Dynamics");
        return (VehicleDynamicsState)dyn.GetValue(value)!;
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
    internal sealed class CaseLog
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
    internal interface IVehicleBodyView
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
    internal sealed class LoggingBody : IVehicleBody, IVehicleBodyView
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
        float _terrainLevel = 0f;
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

        // The terrain and water heights the hover cases inject (Q163 / P3.21a): the
        // harness course's own pair, `Course.Ground` 25 m and `Course.Water` 20 m
        // (Harness.cs 385-389), the unequal water and land the row names, so a
        // water-only hover and a terrain-only hover land at different heights. Both
        // default to what every earlier case ran on, 0 m of ground and no water.
        public float TerrainLevel
        {
            get => _terrainLevel;
            set => _terrainLevel = value;
        }

        public float WaterLevel
        {
            get => _waterLevel;
            set => _waterLevel = value;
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
            float r = _terrainLevel;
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
    internal sealed class Rig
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
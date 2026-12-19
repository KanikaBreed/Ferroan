// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// Q164 (P3.21b): the attract-roll and attract-pitch recordings. They run the
// harness's own attract scenarios (Harness.cs 1031-1046: a 1 x 1 x 1 m box
// made VEHICLE_TYPE_BALLOON, buoyancy 1, 15 m up at (128, 128), hover, banking
// and angular friction off, rolled or pitched 30 degrees at 2 s - the release
// - where the vertical attractor alone rights it) at physics rate 0 - one
// physics step per 1/11 s heartbeat, six solver collision steps inside each -
// on the deterministic linux-x64 joltc the pin records (origin Rebuilt, joltc
// 886e0886, Jolt e77f1755), with the shipped [Jolt] section (VehicleBehaviour
// = InWorldz and the effective presets the InWorldz legacy set, JoltConfig.cs
// 305-308) and the injected VehicleClock (ClockEpoch 2000-01-01T00:00:00Z;
// only differences reach the controller).
//
// This is the integrated channel the row's two perturbations close on: the
// roll first, then the pitch, each perturbed once at the release and left to
// the stock InWorldz attractor (VehicleController.cs 2384-2628) over the
// scenario's own 30 s, against the stock Linux x86_64 recording
// (docs/plans/PHASE3-PHYSICS.md section 3, P3.57). The row's "exact
// corrective commands" are the run's own effective vehicle parameters, read
// off the live controller the scenario's type call and overrides left behind
// (`AttractWatch.Read`): every documented float and vector param and the
// engine's flag word, as the controller holds them when the run starts. The
// "bounded integrated return" is the tilt walk the samples carry - the
// per-sample `tilt` word and the `tilt` line's return figures, measured off
// the pin's own samples.
//
// As for boat.txt and carturn.txt, the mode words and the box are read off the
// run itself, not transcribed: `AttractWatch.Read` takes them from the scene
// `Harness.Run` built and the actor its `Setup` placed while both are still
// live, and `AttractWatch.Confirm` refuses to record when any of them is not
// the stock mode the row requires or not a word the shipped section sets for
// itself. The tilt is read the same way: the scenario's `Input` delegate is
// wrapped, so the recorder sees the orientation the harness wrote at the
// first heartbeat at or past `Harness.AttractStart` (Harness.cs 1613-1620),
// before and after, and records what was written - the perturbation - and the
// heartbeat it landed on. A replay feeds the same quaternion at the same
// heartbeat instead of re-deriving either.
//
// The summary carries the pin's own figures, plus the attractor's own: the
// largest tilt and the highest centre (as carturn's `turn` line does), the
// region-exit time, and the return's three figures - the first sample time at
// or under 5 degrees after the tilt heartbeat (a measurement threshold, not an
// acceptance criterion; NaN if the run never gets there), the largest tilt
// over the last five seconds, and the largest horizontal drift of the centre
// from the first sample.
//
// Two reads must match. The pinned checkout is not modified.

using System.Globalization;
using System.Security.Cryptography;
using System.Text;
using Nini.Config;
using OpenMetaverse;
using OpenSim.Region.PhysicsModules.Jolt;
using OpenSim.Region.PhysicsModules.Jolt.Harness;
using OpenSim.Region.PhysicsModules.Jolt.Vehicles;
using OpenSim.Region.PhysicsModules.SharedBase;
// The enum `Harness.MakeVehicle` takes (Harness.cs 639, and the scenario's call
// through SetupAttract at 1722). `OpenSim.Region.PhysicsModules.Jolt.Vehicles`
// declares a second, equal `Vehicle`, and this is the one the harness's own
// scenario names.
using HarnessVehicle = OpenSim.Region.PhysicsModules.SharedBase.Vehicle;

namespace Ferroan.JoltConfigOracle;

static partial class RecordOracle
{
    /// <summary>Q164's roll channel: the harness `attract-roll` scenario, read twice.</summary>
    internal static string AttractRollText() => ReadAttractTwice("attract-roll");

    /// <summary>Q164's pitch channel: the harness `attract-pitch` scenario, read twice.</summary>
    internal static string AttractPitchText() => ReadAttractTwice("attract-pitch");

    static string ReadAttractTwice(string scenarioName)
    {
        string first = CaptureAttract(scenarioName);
        string second = CaptureAttract(scenarioName);
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException(scenarioName + " recording differed between two reads");
        return first;
    }

    // The documented float params, in the order VehicleProperties.cs 83-104
    // declares them - the enum the row cites. The six stubbed InWorldz members
    // after them are not here: no scenario or preset sets one, and a read of a
    // stub would record a default that proves nothing.
    static readonly (string Name, VehFloatParam Key)[] AttractFloats =
    {
        ("AngularDeflectionEfficiency", VehFloatParam.AngularDeflectionEfficiency),
        ("AngularDeflectionTimescale", VehFloatParam.AngularDeflectionTimescale),
        ("BankingEfficiency", VehFloatParam.BankingEfficiency),
        ("BankingMix", VehFloatParam.BankingMix),
        ("BankingTimescale", VehFloatParam.BankingTimescale),
        ("Buoyancy", VehFloatParam.Buoyancy),
        ("HoverEfficiency", VehFloatParam.HoverEfficiency),
        ("HoverHeight", VehFloatParam.HoverHeight),
        ("HoverTimescale", VehFloatParam.HoverTimescale),
        ("LinearDeflectionEfficiency", VehFloatParam.LinearDeflectionEfficiency),
        ("LinearDeflectionTimescale", VehFloatParam.LinearDeflectionTimescale),
        ("VerticalAttractionEfficiency", VehFloatParam.VerticalAttractionEfficiency),
        ("VerticalAttractionTimescale", VehFloatParam.VerticalAttractionTimescale),
    };

    // The vector params, in the order VehicleProperties.cs 111-125 declares
    // them, directions included: the run never sends a motor, and the recorded
    // zero directions are part of the effective set the replay must hold.
    static readonly (string Name, VehVectorParam Key)[] AttractVecs =
    {
        ("LinearFrictionTimescale", VehVectorParam.LinearFrictionTimescale),
        ("AngularFrictionTimescale", VehVectorParam.AngularFrictionTimescale),
        ("LinearMotorDirection", VehVectorParam.LinearMotorDirection),
        ("AngularMotorDirection", VehVectorParam.AngularMotorDirection),
        ("LinearMotorOffset", VehVectorParam.LinearMotorOffset),
        ("LinearMotorTimescale", VehVectorParam.LinearMotorTimescale),
        ("AngularMotorTimescale", VehVectorParam.AngularMotorTimescale),
        ("LinearMotorDecayTimescale", VehVectorParam.LinearMotorDecayTimescale),
        ("AngularMotorDecayTimescale", VehVectorParam.AngularMotorDecayTimescale),
        ("LinearWindEfficiency", VehVectorParam.LinearWindEfficiency),
        ("AngularWindEfficiency", VehVectorParam.AngularWindEfficiency),
    };

    /// <summary>The five seconds the tail figure measures, and the degree bound
    /// the return figure measures against. Both are measurements of the pin's
    /// own run, not acceptance criteria: the row's envelope is the replay's.</summary>
    const double AttractTailSeconds = 5.0;
    const float AttractReturnDegrees = 5f;

    static string CaptureAttract(string scenarioName)
    {
        NativeIdentity native = RequireAnchor();
        Scenario source = Harness.Find(scenarioName);
        if (source == null)
            throw new InvalidOperationException("the harness has no " + scenarioName + " scenario");
        // `ShippedConfig` is the harness's own default (Harness.cs 122) and this
        // recording's claim, so it is set here rather than left to the default:
        // the run starts from the [Jolt] section of RegionServerDefaults.ini,
        // which 1857-1859 copies into the config the scene loads.
        var options = new HarnessOptions { PhysicsRateHz = 0, ShippedConfig = true };
        // The run's own words. `Harness.Run` hands back only the result and
        // disposes the scene with it, so the reads hang off the scenario's own
        // delegates: the `Setup` wrap reads the scene, the actor and the
        // controller's effective parameters while both are still live (the
        // scenario's `MakeVehicle` has run, so the controller exists and holds
        // its type's presets and the scenario's overrides), and the `Input`
        // wrap sees the tilt the harness's own `Tilt` writes at the first
        // heartbeat at or past `Harness.AttractStart` (Harness.cs 1613-1620).
        // `Find` returns the harness list's own scenario, so both delegates go
        // back in the `finally` and the list is left as found - for the second
        // read below and for every other channel this oracle writes.
        var watch = new AttractWatch();
        Action<Run> scenarioSetup = source.Setup;
        Action<Run> scenarioInput = source.Input;
        RunResult result;
        try
        {
            source.Setup = run =>
            {
                scenarioSetup(run);
                watch.Read(run);
            };
            source.Input = run =>
            {
                bool due = !watch.TiltTaken && run.Now >= Harness.AttractStart - 1e-9;
                Quaternion before = due ? run.Actor.Orientation : default;
                scenarioInput(run);
                if (due)
                    watch.NoteTilt(run, before);
            };
            result = Harness.Run(source, options);
        }
        finally
        {
            source.Setup = scenarioSetup;
            source.Input = scenarioInput;
        }
        ConfirmLoaded(native);
        IConfig shipped = Harness.ShippedJolt();
        watch.Confirm(shipped);

        // The run's own constants: Harness.Run takes Duration and Hold from the
        // options or the scenario's delegates (Harness.cs 1847-1848), and the
        // attract scenarios set their release to AttractStart in Setup
        // (Harness.cs 1719), read off the run below.
        double dt = 1.0 / options.RateHz;
        double duration = options.Duration ?? source.DefaultDuration(0f);
        double hold = options.Hold ?? source.DefaultHold(0f);
        (float[] heights, float water) = source.World(0f);
        var text = new StringBuilder();
        text.Append(FormatLine).Append('\n');
        text.Append("channel harness\n");
        text.Append("scenario ").Append(scenarioName).Append('\n');
        text.Append("baseline ").Append(Baseline).Append('\n');
        text.Append("source VehicleController.cs 1132-1175\n");
        text.Append("source VehicleController.cs 1216\n");
        text.Append("source VehicleController.cs 2384-2628\n");
        text.Append("source VehicleProperties.cs 83-104\n");
        text.Append("source VehicleDynamicsState.cs 82-117\n");
        text.Append("source Harness.cs 1031-1046\n");
        text.Append("source Harness.cs 1606-1620\n");
        text.Append("source Harness.cs 1718-1727\n");
        text.Append("source Harness.cs 1885-1946\n");
        text.Append("source JoltPrim.cs 1066-1124\n");
        text.Append("source JoltPrim.cs 1370-1376\n");
        text.Append("native_file ").Append(native.File).Append('\n');
        text.Append("native_size ").Append(native.Bytes.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("native_sha256 ").Append(native.Sha256).Append('\n');
        text.Append("native_rid ").Append(native.Rid).Append('\n');
        text.Append("native_origin ").Append(native.Origin).Append('\n');

        // The vehicle choice the run's own scene and actor carried, confirmed
        // against the section the harness loaded into that scene.
        text.Append("behaviour ").Append(watch.Behaviour).Append('\n');
        text.Append("presets ").Append(watch.Presets).Append('\n');
        text.Append("vehicle_type ").Append(watch.VehicleType.ToString(CultureInfo.InvariantCulture)).Append('\n');

        // The run's inputs, as the harness ran them.
        text.Append("rate_hz ").Append(options.RateHz.ToString("0.###", CultureInfo.InvariantCulture)).Append('\n');
        text.Append("physics_rate_hz ").Append(options.PhysicsRateHz.ToString("0.###", CultureInfo.InvariantCulture)).Append('\n');
        text.Append("collision_steps ").Append(watch.CollisionSteps.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("heartbeat ").Append(F((float)dt)).Append('\n');
        text.Append("duration ").Append(F((float)duration)).Append('\n');
        text.Append("hold ").Append(F((float)hold)).Append('\n');
        text.Append("release_at ").Append(F((float)watch.ReleaseAt)).Append('\n');
        text.Append("warm_up ").Append(options.WarmUpStep ? "1" : "0").Append('\n');
        text.Append("stop_at_rest ").Append(watch.StopAtRest ? "1" : "0").Append('\n');
        text.Append("water ").Append(F(water)).Append('\n');
        text.Append("terrain_level ").Append(F(heights[0])).Append('\n');
        text.Append("terrain_rows ").Append(heights.Length.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("terrain_sha256 ").Append(HashBytes(RawBytes(heights))).Append('\n');

        // The box as Setup placed it, read off the actor the run built:
        // AddBox's size is the full dimension and its position and rotation go
        // to the body as given (Harness.cs 587-597, the scenario's call at
        // 1721), and AsSimulatorAdds then sets the simulator-default wood
        // material - friction 0.6, restitution 0.5, gravity modifier 1,
        // buoyancy 0 (Harness.cs 478-491) - with AddBox's density 1000. The
        // scenario asks for (1, 1, 1) at (128, 128, Course.Ground + 15),
        // identity; these are what the actor says it got. The vehicle's own
        // buoyancy comes from the type's presets, which is why the actor's
        // word below is the preset's and not the material's.
        text.Append("box_size ").Append(F(watch.Size.X)).Append(' ').Append(F(watch.Size.Y)).Append(' ').Append(F(watch.Size.Z)).Append('\n');
        text.Append("box_position ").Append(F(watch.Position.X)).Append(' ').Append(F(watch.Position.Y)).Append(' ').Append(F(watch.Position.Z)).Append('\n');
        text.Append("box_rotation ").Append(F(watch.Rotation.X)).Append(' ').Append(F(watch.Rotation.Y)).Append(' ')
            .Append(F(watch.Rotation.Z)).Append(' ').Append(F(watch.Rotation.W)).Append('\n');
        text.Append("box_density ").Append(F(watch.Density)).Append('\n');
        text.Append("box_friction ").Append(F(watch.Friction)).Append('\n');
        text.Append("box_restitution ").Append(F(watch.Restitution)).Append('\n');
        text.Append("box_gravity_modifier ").Append(F(watch.GravityModifier)).Append('\n');
        text.Append("box_buoyancy ").Append(F(watch.Buoyancy)).Append('\n');

        // The exact corrective commands: the effective parameter set the
        // controller holds when the run starts - the type's presets under the
        // scenario's overrides - as the controller itself answers, not as the
        // scenario's calls would be re-derived. The replay issues the same set
        // and holds it to these words.
        text.Append("vehicle_floats ");
        text.Append(string.Join(' ', AttractFloats.Select(pair =>
            pair.Name + "=" + F(watch.Float(pair.Key)))));
        text.Append('\n');
        text.Append("vehicle_vecs ");
        text.Append(string.Join(' ', AttractVecs.Select(pair =>
        {
            Vector3 v = watch.Vector(pair.Key);
            return pair.Name + "=" + F(v.X) + "-" + F(v.Y) + "-" + F(v.Z);
        })));
        text.Append('\n');
        text.Append("vehicle_flags ").Append(watch.Flags.ToString("X8", CultureInfo.InvariantCulture)).Append('\n');

        // The perturbation, as the harness applied it: the orientation the
        // actor held before the write, the heartbeat the write landed on, the
        // run time of that heartbeat, and the quaternion written. The write is
        // the actor's Orientation setter (JoltPrim.cs 1066-1085): the cache
        // takes the value and the body is repositioned in place, velocity
        // preserved, woken as MayWake says (1370-1375).
        text.Append("tilt_before ").Append(F(watch.TiltBefore.X)).Append(' ').Append(F(watch.TiltBefore.Y)).Append(' ')
            .Append(F(watch.TiltBefore.Z)).Append(' ').Append(F(watch.TiltBefore.W)).Append('\n');
        text.Append("tilt_heartbeat ").Append(watch.TiltHeartbeat.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("tilt_at ").Append(F((float)watch.TiltNow)).Append('\n');
        text.Append("tilt_rotation ").Append(F(watch.TiltRotation.X)).Append(' ').Append(F(watch.TiltRotation.Y)).Append(' ')
            .Append(F(watch.TiltRotation.Z)).Append(' ').Append(F(watch.TiltRotation.W)).Append('\n');

        int frames = (int)Math.Ceiling(duration / dt - 1e-9);
        // The scenario has no stop rule of its own (StopAtRest is the run's,
        // and the box never leaves the region), so the run carries every
        // heartbeat of its 30 s; a run that stopped early would not be the
        // row's window and is refused here rather than recorded.
        if (result.Samples.Count != frames)
            throw new InvalidOperationException(
                scenarioName + " ran " + result.Samples.Count.ToString(CultureInfo.InvariantCulture)
                + " samples, not the scenario's " + frames.ToString(CultureInfo.InvariantCulture) + " heartbeats");
        text.Append("sample_count ").Append(result.Samples.Count.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("frames ").Append(frames.ToString(CultureInfo.InvariantCulture)).Append('\n');
        AppendSummary(text, result.Summary);

        // The attractor's own figures, measured off the pin's samples: the
        // summary's largest tilt and highest centre, the region-exit time the
        // summary sets after the fact, and the return's three - the first
        // sample time at or under the bound after the tilt heartbeat, the
        // largest tilt over the tail window, and the largest horizontal drift
        // of the centre from the first sample.
        Summary summary = result.Summary;
        Vector3 start = result.Samples[0].Position;
        double returnT = double.NaN;
        float tailMax = 0f;
        float drift = 0f;
        int tailFrom = Math.Max(0, result.Samples.Count - (int)Math.Round(AttractTailSeconds * options.RateHz));
        for (int i = 0; i < result.Samples.Count; i++)
        {
            Sample s = result.Samples[i];
            float dx = s.Position.X - start.X;
            float dy = s.Position.Y - start.Y;
            drift = Math.Max(drift, MathF.Sqrt(dx * dx + dy * dy));
            if (i < watch.TiltHeartbeat)
                continue;
            if (double.IsNaN(returnT) && s.Tilt <= AttractReturnDegrees)
                returnT = s.T;
            if (i >= tailFrom)
                tailMax = MathF.Max(tailMax, s.Tilt);
        }
        text.Append("tilt max_tilt=").Append(F(summary.MaxTilt));
        text.Append(" peak_height=").Append(F(summary.PeakHeight));
        text.Append(" left_region_t=").Append(summary.LeftRegionT.ToString("R", CultureInfo.InvariantCulture));
        text.Append(" return_t=").Append(returnT.ToString("R", CultureInfo.InvariantCulture));
        text.Append(" tail_max_tilt=").Append(F(tailMax));
        text.Append(" max_horizontal_drift=").Append(F(drift));
        text.Append('\n');

        foreach ((int index, Sample sample) in result.Samples.Index())
        {
            text.Append("i=").Append(index.ToString(CultureInfo.InvariantCulture));
            text.Append(" t=").Append(D(sample.T));
            text.Append(" px=").Append(F(sample.Position.X));
            text.Append(" py=").Append(F(sample.Position.Y));
            text.Append(" pz=").Append(F(sample.Position.Z));
            text.Append(" vx=").Append(F(sample.Velocity.X));
            text.Append(" vy=").Append(F(sample.Velocity.Y));
            text.Append(" vz=").Append(F(sample.Velocity.Z));
            text.Append(" wx=").Append(F(sample.AngularVelocity.X));
            text.Append(" wy=").Append(F(sample.AngularVelocity.Y));
            text.Append(" wz=").Append(F(sample.AngularVelocity.Z));
            text.Append(" qx=").Append(F(sample.Rotation.X));
            text.Append(" qy=").Append(F(sample.Rotation.Y));
            text.Append(" qz=").Append(F(sample.Rotation.Z));
            text.Append(" qw=").Append(F(sample.Rotation.W));
            text.Append(" tilt=").Append(F(sample.Tilt));
            text.Append(" touching=").Append(sample.Touching ? "1" : "0");
            text.Append(" awake_bodies=").Append(sample.Active.ToString(CultureInfo.InvariantCulture));
            text.Append(" height=").Append(F(sample.Height));
            text.Append('\n');
        }
        return text.ToString().Replace("\r\n", "\n");
    }

    /// <summary>The attract run's own words, read off the scene, the actor and
    /// the controller the scenario's `Setup` left, and the checks that tie them
    /// to the shipped [Jolt] section the harness loaded into that scene, to the
    /// scenario's own release, and to the mode the row requires.</summary>
    sealed class AttractWatch
    {
        public string Behaviour;
        public string Presets;
        public int VehicleType;
        public int CollisionSteps;
        public Vector3 Size;
        public Vector3 Position;
        public Quaternion Rotation;
        public float Density;
        public float Friction;
        public float Restitution;
        public float GravityModifier;
        public float Buoyancy;
        public double ReleaseAt;
        public bool StopAtRest;

        /// <summary>The effective parameter set, as the controller answers it.</summary>
        public readonly Dictionary<VehFloatParam, float> FloatValues = new();
        public readonly Dictionary<VehVectorParam, Vector3> VecValues = new();
        public int Flags;

        /// <summary>The perturbation, as the harness applied it.</summary>
        public bool TiltTaken;
        public int TiltHeartbeat = -1;
        public double TiltNow;
        public Quaternion TiltBefore;
        public Quaternion TiltRotation;

        public float Float(VehFloatParam key) => FloatValues[key];
        public Vector3 Vector(VehVectorParam key) => VecValues[key];

        /// <summary>Reads the run while it is live. `JoltScene.VehicleSettings`
        /// is what `JoltConfig.ToVehicleSettings` (JoltConfig.cs 330-333) handed
        /// the controllers when the loaded section built it (JoltScene.cs 97 and
        /// 406), `CollisionSteps` the solver's count for the step rate the scene
        /// runs at (JoltScene.cs 158 and 473, from `CollisionStepsAt`,
        /// JoltConfig.cs 409-412), and the type code the one `MakeVehicle` put
        /// on the actor (Harness.cs 639-646, through SceneObjectPart's
        /// `PhysActor.VehicleType = type` at 3892). The controller is the one
        /// `EnsureVehicle` built for that type call (JoltPrim.cs 2303-2310), so
        /// its parameter reads are the run's own effective set; the first two
        /// scene words and the controller field are internal or private to
        /// their module, so they are read by reflection, as the other harness
        /// recordings read the scene's own settings.</summary>
        public void Read(Run run)
        {
            if (run.PhysicsScene is not JoltScene scene)
                throw new InvalidOperationException("the attract run's scene was not Jolt");
            object settings = Member(scene, "VehicleSettings");
            Behaviour = ((VehicleBehaviour)Member(settings, "Behaviour")).ToString();
            Presets = ((VehiclePresetSet)Member(settings, "Presets")).ToString();
            CollisionSteps = (int)Member(scene, "CollisionSteps");
            PhysicsActor actor = run.Actor;
            if (actor == null)
                throw new InvalidOperationException("the attract scenario placed no actor");
            VehicleType = actor.VehicleType;
            Size = run.ActorSize;
            Position = actor.Position;
            Rotation = actor.Orientation;
            Density = actor.Density;
            Friction = actor.Friction;
            Restitution = actor.Restitution;
            GravityModifier = actor.GravModifier;
            Buoyancy = actor.Buoyancy;
            ReleaseAt = run.ReleaseAt;
            StopAtRest = run.StopAtRest;
            VehicleController controller = (VehicleController)Member(actor, "_vehicle");
            if (controller == null)
                throw new InvalidOperationException("the actor carries no vehicle controller");
            foreach ((string name, VehFloatParam key) in AttractFloats)
                FloatValues[key] = controller.GetFloatParam(key);
            foreach ((string name, VehVectorParam key) in AttractVecs)
                VecValues[key] = controller.GetVecParam(key);
            object props = Member(controller, "_props");
            Flags = (int)(ExtendedVehicleFlags)Member(props, "Flags");
        }

        /// <summary>Takes the perturbation the scenario's `Input` just wrote:
        /// the orientation before the harness's `Tilt` ran, the one it left,
        /// the heartbeat's time and its index. Called after the original
        /// delegate, so the write has landed.</summary>
        public void NoteTilt(Run run, Quaternion before)
        {
            TiltTaken = true;
            TiltBefore = before;
            TiltRotation = run.Actor.Orientation;
            TiltNow = run.Now;
            TiltHeartbeat = (int)Math.Round(run.Now / run.Dt);
        }

        /// <summary>Refuses to record when the run's words are not the stock
        /// mode the row requires, not what the shipped section sets for itself,
        /// or not the scenario's own run. Every expectation below is the pin's
        /// own enum member, const or the section's own key, never a transcribed
        /// word.</summary>
        public void Confirm(IConfig shipped)
        {
            // The mode the row requires: the stock InWorldz behaviour and, under
            // it with `VehiclePresets` unset, the legacy preset values
            // (JoltConfig.cs 305-308).
            Require(Behaviour, VehicleBehaviour.InWorldz.ToString(), "the run's vehicle behaviour");
            Require(Presets, VehiclePresetSet.Legacy.ToString(), "the run's effective presets");
            // The type code is the enum member the scenario's own `MakeVehicle`
            // call names (Harness.cs 1722).
            int balloon = (int)HarnessVehicle.TYPE_BALLOON;
            if (VehicleType != balloon)
                throw new InvalidOperationException(
                    "the actor carries vehicle type " + VehicleType.ToString(CultureInfo.InvariantCulture)
                    + "; the scenario makes " + HarnessVehicle.TYPE_BALLOON);
            // The section's own spellings, where it sets one: `VehiclePresets`
            // overrides the behaviour's set where the section sets it
            // (JoltConfig.cs 306), so a section that set it to Documented has to
            // be seen here rather than read off the run's word alone.
            Same(shipped, "VehicleBehaviour", Behaviour);
            Same(shipped, "VehiclePresets", Presets);
            // The solver's steps at the rate the run took. `PhysicsStepRate` is
            // 0, so `CollisionStepsAt(0)` is the section's own `CollisionSteps`
            // (JoltConfig.cs 409-412) and the scene solves with it (473).
            string steps = shipped.Get("CollisionSteps");
            if (steps == null
                || !int.TryParse(steps.Trim(), NumberStyles.Integer, CultureInfo.InvariantCulture, out int want)
                || want != CollisionSteps)
            {
                throw new InvalidOperationException(
                    "the shipped [Jolt] section sets CollisionSteps " + (steps ?? "nothing")
                    + " and the run solved with " + CollisionSteps.ToString(CultureInfo.InvariantCulture));
            }
            // The scenario's own release relation: SetupAttract sets the
            // release to AttractStart (Harness.cs 1720), and the tilt lands at
            // the same time (1613-1620). A run that released elsewhere, or
            // never tilted, is not the row's perturbation.
            if (Math.Abs(ReleaseAt - Harness.AttractStart) > 1e-12)
                throw new InvalidOperationException(
                    "the run released at " + ReleaseAt.ToString("R", CultureInfo.InvariantCulture)
                    + " s, not at Harness.AttractStart "
                    + Harness.AttractStart.ToString("R", CultureInfo.InvariantCulture));
            if (!TiltTaken)
                throw new InvalidOperationException("the run never reached the tilt heartbeat");
            if (TiltRotation.Equals(TiltBefore))
                throw new InvalidOperationException("the tilt write changed nothing");
            if (Math.Abs(TiltNow - Harness.AttractStart) > 1e-9)
                throw new InvalidOperationException(
                    "the tilt landed at " + TiltNow.ToString("R", CultureInfo.InvariantCulture)
                    + " s, not at Harness.AttractStart");
            if (TiltHeartbeat < 0)
                throw new InvalidOperationException("the tilt has no heartbeat");
        }

        static void Require(string got, string want, string what)
        {
            if (!string.Equals(got, want, StringComparison.Ordinal))
                throw new InvalidOperationException(
                    what + " is " + got + "; the row's attract channel requires " + want);
        }

        /// <summary>A key the section leaves out takes the module's compiled
        /// default, which the run's own word already says; one it sets must
        /// spell what the run ended up with.</summary>
        static void Same(IConfig shipped, string key, string got)
        {
            string raw = shipped.Get(key);
            if (raw == null)
                return;
            if (!string.Equals(raw.Trim(), got, StringComparison.OrdinalIgnoreCase))
                throw new InvalidOperationException(
                    "the shipped [Jolt] section sets " + key + " = " + raw.Trim()
                    + " and the run ran with " + got);
        }
    }
}
// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// Calls VehicleController type, preset and parameter mutation on a body that
// does not step. The stored floats, vectors, reference frame and flags are
// what GetFloatParam, GetVecParam, Flags and ReferenceFrame return.
// VehicleController.cs 411-423, 462-505, 513-849 and 3648-4107.
// HalcyonVehicleLaws.MaxWindEfficiency is the wind clamp. No Step.
using System.Globalization;
using System.Reflection;
using System.Security.Cryptography;
using System.Text;
using OpenMetaverse;
using OpenSim.Region.PhysicsModules.Jolt.Vehicles;

namespace Ferroan.JoltConfigOracle;

static class VehicleParamsOracle
{
    internal static string Capture()
    {
        if (!BitConverter.IsLittleEndian)
            throw new InvalidOperationException("the vehicle digest is little-endian");
        string first = Build();
        string second = Build();
        if (first != second)
            throw new InvalidOperationException("vehicle capture differed between two reads");
        return first;
    }

    static string Build()
    {
        var text = new StringBuilder();
        using var sha = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
        text.Append("format 1\n");
        text.Append("byte_order little-endian\n");
        text.Append("source VehicleController.cs 411-423 462-505 513-849 3648-4107\n");
        text.Append("law HalcyonVehicleLaws.MaxWindEfficiency\n");
        text.Append("simulated false\n");
        text.Append("ground ").Append(Bits(1f)).Append('\n');

        void Emit(string name, string op, VehicleController controller, VehicleBehaviour behaviour, VehiclePresetSet presets)
        {
            byte[] state = State(controller, behaviour, presets);
            sha.AppendData(state);
            text.Append("case ").Append(name).Append('\n');
            text.Append("op ").Append(op).Append('\n');
            text.Append("state ").Append(Hex(SHA256.HashData(state))).Append('\n');
            Show(text, name, controller);
        }

        var modes = new (VehicleBehaviour Behaviour, string Name)[]
        {
            (VehicleBehaviour.InWorldz, "inworldz"),
            (VehicleBehaviour.SecondLife, "secondlife"),
        };
        var types = new (int Code, string Name)[]
        {
            (0, "none"),
            (1, "sled"),
            (2, "car"),
            (3, "boat"),
            (4, "airplane"),
            (5, "balloon"),
            (10001, "sailboat"),
            (10002, "motorcycle"),
        };
        foreach (var mode in modes)
        {
            foreach (var type in types)
            {
                string name = "documented-" + mode.Name + "-" + type.Name;
                var controller = Open(VehiclePresetSet.Documented, mode.Behaviour, type.Code);
                Emit(name, "preset documented " + mode.Name + " " + type.Code.ToString(CultureInfo.InvariantCulture), controller, mode.Behaviour, VehiclePresetSet.Documented);
            }
        }
        foreach (var mode in modes)
        {
            var controller = Open(VehiclePresetSet.Legacy, mode.Behaviour, (int)Vehicle.TYPE_CAR);
            Emit("legacy-" + mode.Name + "-car", "preset legacy " + mode.Name + " 2", controller, mode.Behaviour, VehiclePresetSet.Legacy);
        }

        Float("buoyancy-high-inworldz", VehicleBehaviour.InWorldz, "inworldz", (int)Vehicle.TYPE_BOAT, (int)Vehicle.BUOYANCY, 40f, Emit);
        Float("buoyancy-high-secondlife", VehicleBehaviour.SecondLife, "secondlife", (int)Vehicle.TYPE_BOAT, (int)Vehicle.BUOYANCY, 40f, Emit);
        Float("buoyancy-low-inworldz", VehicleBehaviour.InWorldz, "inworldz", (int)Vehicle.TYPE_BOAT, (int)Vehicle.BUOYANCY, -5f, Emit);
        Float("buoyancy-low-secondlife", VehicleBehaviour.SecondLife, "secondlife", (int)Vehicle.TYPE_BOAT, (int)Vehicle.BUOYANCY, -5f, Emit);
        Float("buoyancy-nan-inworldz", VehicleBehaviour.InWorldz, "inworldz", (int)Vehicle.TYPE_BOAT, (int)Vehicle.BUOYANCY, float.NaN, Emit);
        Float("buoyancy-inf-inworldz", VehicleBehaviour.InWorldz, "inworldz", (int)Vehicle.TYPE_BOAT, (int)Vehicle.BUOYANCY, float.PositiveInfinity, Emit);
        Float("hover-height-low", VehicleBehaviour.InWorldz, "inworldz", (int)Vehicle.TYPE_CAR, (int)Vehicle.HOVER_HEIGHT, -1000f, Emit);
        Float("hover-height-high", VehicleBehaviour.InWorldz, "inworldz", (int)Vehicle.TYPE_CAR, (int)Vehicle.HOVER_HEIGHT, 20000f, Emit);
        Float("inverted-low", VehicleBehaviour.InWorldz, "inworldz", (int)Vehicle.TYPE_CAR, (int)Vehicle.INVERTED_BANKING_MODIFIER, -20f, Emit);
        Float("inverted-high", VehicleBehaviour.InWorldz, "inworldz", (int)Vehicle.TYPE_CAR, (int)Vehicle.INVERTED_BANKING_MODIFIER, 20f, Emit);
        Float("efficiency-high", VehicleBehaviour.InWorldz, "inworldz", (int)Vehicle.TYPE_CAR, (int)Vehicle.LINEAR_DEFLECTION_EFFICIENCY, 2f, Emit);
        Float("banking-low", VehicleBehaviour.InWorldz, "inworldz", (int)Vehicle.TYPE_CAR, (int)Vehicle.BANKING_EFFICIENCY, -2f, Emit);
        Float("banking-mix-high", VehicleBehaviour.InWorldz, "inworldz", (int)Vehicle.TYPE_CAR, (int)Vehicle.BANKING_MIX, 2f, Emit);
        Float("friction-scalar-low", VehicleBehaviour.InWorldz, "inworldz", (int)Vehicle.TYPE_CAR, (int)Vehicle.LINEAR_FRICTION_TIMESCALE, 0f, Emit);
        Float("hover-timescale-high", VehicleBehaviour.InWorldz, "inworldz", (int)Vehicle.TYPE_CAR, (int)Vehicle.HOVER_TIMESCALE, 10000f, Emit);
        Float("attract-high", VehicleBehaviour.InWorldz, "inworldz", (int)Vehicle.TYPE_CAR, (int)Vehicle.VERTICAL_ATTRACTION_TIMESCALE, 10000f, Emit);
        Float("decay-high-inworldz", VehicleBehaviour.InWorldz, "inworldz", (int)Vehicle.TYPE_CAR, (int)Vehicle.LINEAR_MOTOR_DECAY_TIMESCALE, 5000f, Emit);
        Float("decay-high-secondlife", VehicleBehaviour.SecondLife, "secondlife", (int)Vehicle.TYPE_CAR, (int)Vehicle.LINEAR_MOTOR_DECAY_TIMESCALE, 5000f, Emit);
        Float("offset-high", VehicleBehaviour.InWorldz, "inworldz", (int)Vehicle.TYPE_CAR, (int)Vehicle.LINEAR_MOTOR_OFFSET, 250f, Emit);
        Float("motor-scalar-high", VehicleBehaviour.InWorldz, "inworldz", (int)Vehicle.TYPE_CAR, (int)Vehicle.LINEAR_MOTOR_DIRECTION, 300f, Emit);
        Float("mouselook-low", VehicleBehaviour.InWorldz, "inworldz", (int)Vehicle.TYPE_CAR, (int)Vehicle.MOUSELOOK_AZIMUTH, 0f, Emit);
        Float("disable-above", VehicleBehaviour.InWorldz, "inworldz", (int)Vehicle.TYPE_CAR, (int)Vehicle.DISABLE_MOTORS_ABOVE, 99f, Emit);
        Float("hover-legacy-inworldz", VehicleBehaviour.InWorldz, "inworldz", (int)Vehicle.TYPE_BOAT, (int)Vehicle.HOVER_EFFICIENCY, 0f, Emit);
        Float("hover-legacy-secondlife", VehicleBehaviour.SecondLife, "secondlife", (int)Vehicle.TYPE_BOAT, (int)Vehicle.HOVER_EFFICIENCY, 0f, Emit);
        Float("angular-scalar-inworldz", VehicleBehaviour.InWorldz, "inworldz", (int)Vehicle.TYPE_CAR, (int)Vehicle.ANGULAR_MOTOR_DIRECTION, 20f, Emit);
        Float("angular-scalar-secondlife", VehicleBehaviour.SecondLife, "secondlife", (int)Vehicle.TYPE_CAR, (int)Vehicle.ANGULAR_MOTOR_DIRECTION, 20f, Emit);

        Vector("friction-vector", VehicleBehaviour.InWorldz, "inworldz", (int)Vehicle.TYPE_CAR, (int)Vehicle.LINEAR_FRICTION_TIMESCALE, new Vector3(0.001f, 2f, 5000f), Emit);
        Vector("angular-diagonal-inworldz", VehicleBehaviour.InWorldz, "inworldz", (int)Vehicle.TYPE_CAR, (int)Vehicle.ANGULAR_MOTOR_DIRECTION, new Vector3(20f, 20f, 20f), Emit);
        Vector("angular-diagonal-secondlife", VehicleBehaviour.SecondLife, "secondlife", (int)Vehicle.TYPE_CAR, (int)Vehicle.ANGULAR_MOTOR_DIRECTION, new Vector3(20f, 20f, 20f), Emit);
        Vector("motor-vector", VehicleBehaviour.InWorldz, "inworldz", (int)Vehicle.TYPE_CAR, (int)Vehicle.LINEAR_MOTOR_DIRECTION, new Vector3(-300f, 0f, 10f), Emit);
        Vector("timescale-vector-inworldz", VehicleBehaviour.InWorldz, "inworldz", (int)Vehicle.TYPE_CAR, (int)Vehicle.LINEAR_MOTOR_TIMESCALE, new Vector3(0.001f, 2f, 5000f), Emit);
        Vector("timescale-vector-secondlife", VehicleBehaviour.SecondLife, "secondlife", (int)Vehicle.TYPE_CAR, (int)Vehicle.LINEAR_MOTOR_TIMESCALE, new Vector3(0.001f, 2f, 5000f), Emit);
        Vector("decay-vector-inworldz", VehicleBehaviour.InWorldz, "inworldz", (int)Vehicle.TYPE_CAR, (int)Vehicle.LINEAR_MOTOR_DECAY_TIMESCALE, new Vector3(0.001f, 50f, 5000f), Emit);
        Vector("decay-vector-secondlife", VehicleBehaviour.SecondLife, "secondlife", (int)Vehicle.TYPE_CAR, (int)Vehicle.LINEAR_MOTOR_DECAY_TIMESCALE, new Vector3(0.001f, 50f, 5000f), Emit);
        Vector("wind-inworldz", VehicleBehaviour.InWorldz, "inworldz", (int)Vehicle.TYPE_CAR, (int)Vehicle.LINEAR_WIND_EFFICIENCY, new Vector3(12f, -12f, 0.5f), Emit);
        Vector("wind-secondlife", VehicleBehaviour.SecondLife, "secondlife", (int)Vehicle.TYPE_CAR, (int)Vehicle.LINEAR_WIND_EFFICIENCY, new Vector3(12f, -12f, 0.5f), Emit);
        Vector("vector-nan", VehicleBehaviour.InWorldz, "inworldz", (int)Vehicle.TYPE_CAR, (int)Vehicle.LINEAR_FRICTION_TIMESCALE, new Vector3(float.NaN, 1f, 1f), Emit);
        Vector("block-exit", VehicleBehaviour.InWorldz, "inworldz", (int)Vehicle.TYPE_CAR, (int)Vehicle.BLOCK_EXIT, new Vector3(1f, 2f, 3f), Emit);

        Rotation("reference-normalize", new Quaternion(1f, 2f, 3f, 4f), Emit);
        Rotation("reference-nan", new Quaternion(float.NaN, 0f, 0f, 1f), Emit);
        Rotation("reference-zero", new Quaternion(0f, 0f, 0f, 0f), Emit);
        Rotation("roll-frame", Vehicle.ROLL_FRAME, new Quaternion(1f, 0f, 0f, 1f), Emit);

        Flags("flags-wind-bit", (int)Vehicle.TYPE_AIRPLANE, 0x20000, false, Emit);
        Flags("flags-remove-roll", (int)Vehicle.TYPE_AIRPLANE, 2, true, Emit);
        Flags("flags-all-set", (int)Vehicle.TYPE_AIRPLANE, -1, false, Emit);
        Flags("flags-all-remove", (int)Vehicle.TYPE_AIRPLANE, -1, true, Emit);
        Flags("flags-remove-one", (int)Vehicle.TYPE_CAR, 1, true, Emit);

        var unknown = Open(VehiclePresetSet.Documented, VehicleBehaviour.InWorldz, 99);
        Emit("unknown-type", "preset documented inworldz 99", unknown, VehicleBehaviour.InWorldz, VehiclePresetSet.Documented);

        // The constructor installs None before the host assigns Settings.
        var fresh = new VehicleController(new StillBody());
        fresh.GroundGravityFactor = 1f;
        Emit("fresh-none", "fresh documented secondlife 0", fresh, VehicleBehaviour.SecondLife, VehiclePresetSet.Documented);

        var linearCap = OpenLimited(VehiclePresetSet.Documented, VehicleBehaviour.InWorldz, (int)Vehicle.TYPE_CAR, 10f, 120f, false);
        linearCap.ProcessVectorVehicleParam(Vehicle.LINEAR_MOTOR_DIRECTION, new Vector3(20f, 0f, 0f));
        Emit(
            "linear-cap",
            "cap documented inworldz 2 maxlinear 10 vector " + ((int)Vehicle.LINEAR_MOTOR_DIRECTION).ToString(CultureInfo.InvariantCulture) + " " + Bits(20f) + " " + Bits(0f) + " " + Bits(0f),
            linearCap,
            VehicleBehaviour.InWorldz,
            VehiclePresetSet.Documented);

        var decayCap = OpenLimited(VehiclePresetSet.Documented, VehicleBehaviour.InWorldz, (int)Vehicle.TYPE_CAR, 200f, 30f, true);
        decayCap.ProcessFloatVehicleParam(Vehicle.LINEAR_MOTOR_DECAY_TIMESCALE, 5000f);
        Emit(
            "decay-cap",
            "cap documented inworldz 2 maxdecay 30 decayset float " + ((int)Vehicle.LINEAR_MOTOR_DECAY_TIMESCALE).ToString(CultureInfo.InvariantCulture) + " " + Bits(5000f),
            decayCap,
            VehicleBehaviour.InWorldz,
            VehiclePresetSet.Documented);

        float negZero = BitConverter.Int32BitsToSingle(unchecked((int)0x80000000));
        Float("angular-neg-zero", VehicleBehaviour.InWorldz, "inworldz", (int)Vehicle.TYPE_CAR, (int)Vehicle.ANGULAR_DEFLECTION_EFFICIENCY, negZero, Emit);

        text.Append("digest ").Append(Hex(sha.GetHashAndReset())).Append('\n');
        return text.ToString();
    }

    static void Float(string name, VehicleBehaviour behaviour, string behaviourName, int typeCode, int param, float value, Action<string, string, VehicleController, VehicleBehaviour, VehiclePresetSet> emit)
    {
        var controller = Open(VehiclePresetSet.Documented, behaviour, typeCode);
        controller.ProcessFloatVehicleParam((Vehicle)param, value);
        emit(name, "float documented " + behaviourName + " " + typeCode.ToString(CultureInfo.InvariantCulture) + " " + param.ToString(CultureInfo.InvariantCulture) + " " + Bits(value), controller, behaviour, VehiclePresetSet.Documented);
    }

    static void Vector(string name, VehicleBehaviour behaviour, string behaviourName, int typeCode, int param, Vector3 value, Action<string, string, VehicleController, VehicleBehaviour, VehiclePresetSet> emit)
    {
        var controller = Open(VehiclePresetSet.Documented, behaviour, typeCode);
        controller.ProcessVectorVehicleParam((Vehicle)param, value);
        emit(name, "vector documented " + behaviourName + " " + typeCode.ToString(CultureInfo.InvariantCulture) + " " + param.ToString(CultureInfo.InvariantCulture) + " " + Bits(value.X) + " " + Bits(value.Y) + " " + Bits(value.Z), controller, behaviour, VehiclePresetSet.Documented);
    }

    static void Rotation(string name, Quaternion value, Action<string, string, VehicleController, VehicleBehaviour, VehiclePresetSet> emit)
    {
        Rotation(name, Vehicle.REFERENCE_FRAME, value, emit);
    }

    static void Rotation(string name, Vehicle param, Quaternion value, Action<string, string, VehicleController, VehicleBehaviour, VehiclePresetSet> emit)
    {
        var controller = Open(VehiclePresetSet.Documented, VehicleBehaviour.InWorldz, (int)Vehicle.TYPE_CAR);
        controller.ProcessRotationVehicleParam(param, value);
        emit(name, "rotation documented inworldz 2 " + ((int)param).ToString(CultureInfo.InvariantCulture) + " " + Bits(value.X) + " " + Bits(value.Y) + " " + Bits(value.Z) + " " + Bits(value.W), controller, VehicleBehaviour.InWorldz, VehiclePresetSet.Documented);
    }

    static void Flags(string name, int typeCode, int script, bool remove, Action<string, string, VehicleController, VehicleBehaviour, VehiclePresetSet> emit)
    {
        var controller = Open(VehiclePresetSet.Documented, VehicleBehaviour.InWorldz, typeCode);
        controller.ProcessVehicleFlags(script, remove);
        emit(name, "flags documented inworldz " + typeCode.ToString(CultureInfo.InvariantCulture) + " " + script.ToString(CultureInfo.InvariantCulture) + " " + (remove ? "remove" : "set"), controller, VehicleBehaviour.InWorldz, VehiclePresetSet.Documented);
    }

    static VehicleController Open(VehiclePresetSet presets, VehicleBehaviour behaviour, int typeCode)
    {
        var controller = new VehicleController(new StillBody());
        controller.Settings = new VehicleSettings
        {
            Presets = presets,
            Behaviour = behaviour,
        };
        controller.GroundGravityFactor = 1f;
        controller.ProcessTypeChange((Vehicle)typeCode);
        return controller;
    }

    static VehicleController OpenLimited(VehiclePresetSet presets, VehicleBehaviour behaviour, int typeCode, float maxLinear, float maxDecay, bool decaySet)
    {
        var controller = new VehicleController(new StillBody());
        controller.Settings = new VehicleSettings
        {
            Presets = presets,
            Behaviour = behaviour,
            MaxLinearSpeed = maxLinear,
            MaxDecayTimescale = maxDecay,
            MaxDecayTimescaleSet = decaySet,
        };
        controller.GroundGravityFactor = 1f;
        controller.ProcessTypeChange((Vehicle)typeCode);
        return controller;
    }

    static byte[] State(VehicleController controller, VehicleBehaviour behaviour, VehiclePresetSet presets)
    {
        var bytes = new List<byte>();
        bytes.Add(behaviour == VehicleBehaviour.InWorldz ? (byte)1 : (byte)0);
        bytes.Add(presets == VehiclePresetSet.Legacy ? (byte)1 : (byte)0);
        bytes.AddRange(BitConverter.GetBytes((int)controller.Type));
        bytes.AddRange(BitConverter.GetBytes(FlagsOf(controller)));
        bytes.AddRange(BitConverter.GetBytes(controller.GroundGravityFactor));
        foreach (VehFloatParam key in FloatKeys)
            bytes.AddRange(BitConverter.GetBytes(controller.GetFloatParam(key)));
        foreach (VehVectorParam key in VectorKeys)
        {
            Vector3 value = controller.GetVecParam(key);
            bytes.AddRange(BitConverter.GetBytes(value.X));
            bytes.AddRange(BitConverter.GetBytes(value.Y));
            bytes.AddRange(BitConverter.GetBytes(value.Z));
        }
        Quaternion frame = FrameOf(controller);
        bytes.AddRange(BitConverter.GetBytes(frame.X));
        bytes.AddRange(BitConverter.GetBytes(frame.Y));
        bytes.AddRange(BitConverter.GetBytes(frame.Z));
        bytes.AddRange(BitConverter.GetBytes(frame.W));
        return bytes.ToArray();
    }

    static readonly VehFloatParam[] FloatKeys =
    {
        VehFloatParam.AngularDeflectionEfficiency,
        VehFloatParam.AngularDeflectionTimescale,
        VehFloatParam.BankingEfficiency,
        VehFloatParam.BankingMix,
        VehFloatParam.BankingTimescale,
        VehFloatParam.Buoyancy,
        VehFloatParam.HoverEfficiency,
        VehFloatParam.HoverHeight,
        VehFloatParam.HoverTimescale,
        VehFloatParam.LinearDeflectionEfficiency,
        VehFloatParam.LinearDeflectionTimescale,
        VehFloatParam.VerticalAttractionEfficiency,
        VehFloatParam.VerticalAttractionTimescale,
        VehFloatParam.InvertedBankingModifier,
        VehFloatParam.MouselookAltitude,
        VehFloatParam.MouselookAzimuth,
        VehFloatParam.BankingAzimuth,
        VehFloatParam.DisableMotorsAbove,
        VehFloatParam.DisableMotorsAfter,
    };

    static readonly VehVectorParam[] VectorKeys =
    {
        VehVectorParam.LinearFrictionTimescale,
        VehVectorParam.AngularFrictionTimescale,
        VehVectorParam.LinearMotorDirection,
        VehVectorParam.AngularMotorDirection,
        VehVectorParam.LinearMotorOffset,
        VehVectorParam.LinearMotorTimescale,
        VehVectorParam.AngularMotorTimescale,
        VehVectorParam.LinearMotorDecayTimescale,
        VehVectorParam.AngularMotorDecayTimescale,
        VehVectorParam.LinearWindEfficiency,
        VehVectorParam.AngularWindEfficiency,
    };

    static void Show(StringBuilder text, string name, VehicleController controller)
    {
        switch (name)
        {
            case "documented-inworldz-boat":
                One(text, name, "buoyancy", Bits(controller.GetFloatParam(VehFloatParam.Buoyancy)));
                One(text, name, "flags", FlagsOf(controller).ToString("X8"));
                One(text, name, "hover_timescale", Bits(controller.GetFloatParam(VehFloatParam.HoverTimescale)));
                Vec(text, name, "linear_friction", controller, VehVectorParam.LinearFrictionTimescale);
                break;
            case "documented-inworldz-balloon":
                One(text, name, "flags", FlagsOf(controller).ToString("X8"));
                Vec(text, name, "wind", controller, VehVectorParam.LinearWindEfficiency);
                break;
            case "documented-secondlife-balloon":
                One(text, name, "flags", FlagsOf(controller).ToString("X8"));
                break;
            case "documented-inworldz-sailboat":
                One(text, name, "buoyancy", Bits(controller.GetFloatParam(VehFloatParam.Buoyancy)));
                break;
            case "documented-secondlife-sailboat":
                One(text, name, "buoyancy", Bits(controller.GetFloatParam(VehFloatParam.Buoyancy)));
                break;
            case "documented-inworldz-car":
                Vec(text, name, "linear_friction", controller, VehVectorParam.LinearFrictionTimescale);
                One(text, name, "flags", FlagsOf(controller).ToString("X8"));
                break;
            case "legacy-inworldz-car":
                Vec(text, name, "linear_friction", controller, VehVectorParam.LinearFrictionTimescale);
                break;
            case "documented-inworldz-sled":
                One(text, name, "hover_timescale", Bits(controller.GetFloatParam(VehFloatParam.HoverTimescale)));
                break;
            case "documented-inworldz-airplane":
                One(text, name, "flags", FlagsOf(controller).ToString("X8"));
                One(text, name, "banking_efficiency", Bits(controller.GetFloatParam(VehFloatParam.BankingEfficiency)));
                break;
            case "buoyancy-high-inworldz":
            case "buoyancy-high-secondlife":
            case "buoyancy-low-inworldz":
            case "buoyancy-low-secondlife":
            case "buoyancy-nan-inworldz":
                One(text, name, "buoyancy", Bits(controller.GetFloatParam(VehFloatParam.Buoyancy)));
                break;
            case "decay-high-inworldz":
            case "decay-high-secondlife":
                Vec(text, name, "linear_decay", controller, VehVectorParam.LinearMotorDecayTimescale);
                break;
            case "angular-diagonal-inworldz":
            case "angular-diagonal-secondlife":
            case "angular-scalar-inworldz":
            case "angular-scalar-secondlife":
                Vec(text, name, "angular_motor", controller, VehVectorParam.AngularMotorDirection);
                break;
            case "timescale-vector-inworldz":
            case "timescale-vector-secondlife":
                Vec(text, name, "linear_timescale", controller, VehVectorParam.LinearMotorTimescale);
                break;
            case "wind-inworldz":
            case "wind-secondlife":
                Vec(text, name, "wind", controller, VehVectorParam.LinearWindEfficiency);
                break;
            case "hover-legacy-inworldz":
            case "hover-legacy-secondlife":
                One(text, name, "hover_timescale", Bits(controller.GetFloatParam(VehFloatParam.HoverTimescale)));
                One(text, name, "hover_efficiency", Bits(controller.GetFloatParam(VehFloatParam.HoverEfficiency)));
                break;
            case "flags-wind-bit":
            case "flags-remove-roll":
            case "flags-all-set":
            case "flags-all-remove":
            case "flags-remove-one":
                One(text, name, "flags", FlagsOf(controller).ToString("X8"));
                break;
            case "reference-normalize":
            case "reference-nan":
            case "reference-zero":
            case "roll-frame":
                Frame(text, name, controller);
                break;
            case "friction-vector":
            case "friction-scalar-low":
            case "vector-nan":
            case "block-exit":
                Vec(text, name, "linear_friction", controller, VehVectorParam.LinearFrictionTimescale);
                break;
            case "offset-high":
                Vec(text, name, "linear_offset", controller, VehVectorParam.LinearMotorOffset);
                break;
            case "motor-scalar-high":
            case "motor-vector":
                Vec(text, name, "linear_motor", controller, VehVectorParam.LinearMotorDirection);
                break;
            case "mouselook-low":
                One(text, name, "mouselook_azimuth", Bits(controller.GetFloatParam(VehFloatParam.MouselookAzimuth)));
                break;
            case "disable-above":
                One(text, name, "disable_above", Bits(controller.GetFloatParam(VehFloatParam.DisableMotorsAbove)));
                break;
            case "unknown-type":
                One(text, name, "type", ((int)controller.Type).ToString(CultureInfo.InvariantCulture));
                One(text, name, "flags", FlagsOf(controller).ToString("X8"));
                break;
            case "fresh-none":
                One(text, name, "hover_timescale", Bits(controller.GetFloatParam(VehFloatParam.HoverTimescale)));
                Vec(text, name, "linear_timescale", controller, VehVectorParam.LinearMotorTimescale);
                break;
            case "linear-cap":
                Vec(text, name, "linear_motor", controller, VehVectorParam.LinearMotorDirection);
                break;
            case "decay-cap":
                Vec(text, name, "linear_decay", controller, VehVectorParam.LinearMotorDecayTimescale);
                break;
            case "angular-neg-zero":
                One(text, name, "angular_efficiency", Bits(controller.GetFloatParam(VehFloatParam.AngularDeflectionEfficiency)));
                break;
        }
    }

    static void One(StringBuilder text, string name, string field, string bits)
    {
        text.Append("show ").Append(name).Append(' ').Append(field).Append(' ').Append(bits).Append('\n');
    }

    static void Vec(StringBuilder text, string name, string field, VehicleController controller, VehVectorParam key)
    {
        Vector3 value = controller.GetVecParam(key);
        One(text, name, field, Bits(value.X) + " " + Bits(value.Y) + " " + Bits(value.Z));
    }

    static void Frame(StringBuilder text, string name, VehicleController controller)
    {
        Quaternion value = FrameOf(controller);
        One(text, name, "reference", Bits(value.X) + " " + Bits(value.Y) + " " + Bits(value.Z) + " " + Bits(value.W));
    }

    static int FlagsOf(VehicleController controller)
    {
        PropertyInfo property = typeof(VehicleController).GetProperty("Flags", BindingFlags.Instance | BindingFlags.NonPublic)
            ?? throw new InvalidOperationException("VehicleController.Flags is missing");
        return (int)(ExtendedVehicleFlags)property.GetValue(controller);
    }

    static Quaternion FrameOf(VehicleController controller)
    {
        PropertyInfo property = typeof(VehicleController).GetProperty("ReferenceFrame", BindingFlags.Instance | BindingFlags.NonPublic)
            ?? throw new InvalidOperationException("VehicleController.ReferenceFrame is missing");
        return (Quaternion)property.GetValue(controller);
    }

    static string Bits(float value) => BitConverter.SingleToInt32Bits(value).ToString("X8");

    static string Hex(byte[] bytes) => Convert.ToHexString(bytes);

    sealed class StillBody : IVehicleBody
    {
        public Vector3 Position => Vector3.Zero;
        public Quaternion Orientation => Quaternion.Identity;
        public Vector3 LinearVelocity { get; set; }
        public Vector3 AngularVelocity { get; set; }
        public float Mass => 1f;
        public Vector3 InertiaDiagonal => Vector3.One;
        public Vector3 Gravity => new Vector3(0f, 0f, -9.80665f);
        public void SetGravityFactor(float factor) { }
        public bool HasCollision => false;
        public void AddForce(Vector3 force) { }
        public void AddTorque(Vector3 torque) { }
        public void KeepAwake() { }
        public float GetTerrainHeight(Vector3 pos) => 0f;
        public float GetWaterLevel(Vector3 pos) => 0f;
    }
}

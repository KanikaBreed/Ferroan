// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// Calls the pure Halcyon move-to-target, hover and ground-repel laws. No body
// is built and Foundation.Init is not called. The ground height is an argument,
// so TerrainHeightAt is not sampled.

using System.Globalization;
using System.Numerics;
using System.Reflection;
using System.Security.Cryptography;
using System.Text;

namespace Ferroan.JoltConfigOracle;

static class TargetsOracle
{
    internal static string Capture()
    {
        Type type = typeof(OpenSim.Region.PhysicsModules.Jolt.JoltScene).Assembly
            .GetType("OpenSim.Region.PhysicsModules.Jolt.HalcyonBasicForces")
            ?? throw new InvalidOperationException("HalcyonBasicForces was not loaded");
        MethodInfo move = Method(type, "MoveToVelocity");
        MethodInfo hover = Method(type, "Hover");
        MethodInfo height = Method(type, "HeightAbove");
        Type hoverType = height.GetParameters()[0].ParameterType;
        float region = 1f / 45f;

        var text = new StringBuilder();
        text.Append("format 1\n");
        text.Append("method MoveToVelocity\n");
        text.Append("method Hover\n");
        text.Append("method HeightAbove\n");
        text.Append("source HalcyonBasicForces.cs 115-119\n");
        text.Append("source HalcyonBasicForces.cs 183-235\n");
        text.Append("header HalcyonBasicForces.cs 1-33\n");
        text.Append("header BasicForcesStepProvider.cs 1-39\n");
        text.Append("native not_called\n");
        text.Append("terrain not_sampled\n");
        text.Append("vehicle not_used\n");
        text.Append("cases 9\n");

        Move(text, move, "move-approach", 4f, 0f, 1f, 0.5f, 0.015f);
        Move(text, move, "move-region", 4f, 0f, 1f, 0.5f, region);
        Move(text, move, "move-cancel", 0f, 0f, 0f, 0.5f, 0.015f);
        Hover(text, hover, "hover-low", 10f, 12f, 0.5f, false, 0f, region);
        Hover(text, hover, "hover-high", 14f, 12f, 0.5f, false, 0.2f, region);
        Hover(text, hover, "hover-settle", 12f, 12f, 0.5f, false, 0.2f, region);
        Hover(text, hover, "repel-low", 10f, 12f, 0.5f, true, -0.3f, region);
        Hover(text, hover, "repel-cancel", 14f, 12f, 0.5f, true, 0.2f, region);
        Height(text, height, hoverType, "height-offgrid", "Ground", 21.25f, 20.25f, 19f);

        string body = text.ToString();
        text.Append("digest ").Append(Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(body)))).Append('\n');
        return text.ToString();
    }

    static void Move(StringBuilder text, MethodInfo method, string name, float x, float y, float z, float tau, float step)
    {
        object velocity = Invoke(method, new Vector3(x, y, z), tau, step);
        text.Append("case ").Append(name).Append('\n');
        text.Append("kind move\n");
        text.Append("distance ").Append(Bits(x)).Append(' ').Append(Bits(y)).Append(' ').Append(Bits(z)).Append('\n');
        text.Append("tau ").Append(Bits(tau)).Append('\n');
        text.Append("step ").Append(Bits(step)).Append('\n');
        text.Append("velocity ").Append(Bits(Field(velocity, "X"))).Append(' ')
            .Append(Bits(Field(velocity, "Y"))).Append(' ')
            .Append(Bits(Field(velocity, "Z"))).Append('\n');
    }

    static void Hover(StringBuilder text, MethodInfo method, string name, float above, float height, float tau, bool repel, float vz, float step)
    {
        object result = Invoke(method, above, height, tau, repel, vz, step);
        text.Append("case ").Append(name).Append('\n');
        text.Append("kind hover\n");
        text.Append("height_above ").Append(Bits(above)).Append('\n');
        text.Append("height ").Append(Bits(height)).Append('\n');
        text.Append("tau ").Append(Bits(tau)).Append('\n');
        text.Append("repel ").Append(repel ? "true" : "false").Append('\n');
        text.Append("vz ").Append(Bits(vz)).Append('\n');
        text.Append("step ").Append(Bits(step)).Append('\n');
        text.Append("velocity ").Append(Bits((float)Prop(result, "VerticalVelocity"))).Append('\n');
        text.Append("gravity_off ").Append((bool)Prop(result, "GravityOff") ? "true" : "false").Append('\n');
        text.Append("acts ").Append((bool)Prop(result, "Acts") ? "true" : "false").Append('\n');
    }

    static void Height(StringBuilder text, MethodInfo method, Type hoverType, string name, string kind, float z, float ground, float water)
    {
        object mode = Enum.Parse(hoverType, kind);
        float above = (float)Invoke(method, mode, z, ground, water);
        text.Append("case ").Append(name).Append('\n');
        text.Append("kind height\n");
        text.Append("hover_type ").Append(kind).Append('\n');
        text.Append("z ").Append(Bits(z)).Append('\n');
        text.Append("ground ").Append(Bits(ground)).Append('\n');
        text.Append("water ").Append(Bits(water)).Append('\n');
        text.Append("height_above ").Append(Bits(above)).Append('\n');
    }

    static MethodInfo Method(Type type, string name)
    {
        return type.GetMethod(name, BindingFlags.Public | BindingFlags.Static)
            ?? throw new InvalidOperationException(name + " was not found");
    }

    static object Invoke(MethodInfo method, params object[] args)
    {
        try
        {
            return method.Invoke(null, args) ?? throw new InvalidOperationException(method.Name + " returned null");
        }
        catch (TargetInvocationException exception)
        {
            throw exception.InnerException ?? exception;
        }
    }

    static float Field(object value, string name)
    {
        FieldInfo field = value.GetType().GetField(name)
            ?? throw new InvalidOperationException(name + " was not found");
        return (float)field.GetValue(value);
    }

    static object Prop(object value, string name)
    {
        PropertyInfo property = value.GetType().GetProperty(name)
            ?? throw new InvalidOperationException(name + " was not found");
        return property.GetValue(value) ?? throw new InvalidOperationException(name + " was null");
    }

    static string Bits(float value)
    {
        return BitConverter.SingleToInt32Bits(value).ToString("X8", CultureInfo.InvariantCulture);
    }
}

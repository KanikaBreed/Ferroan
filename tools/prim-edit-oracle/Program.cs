// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using OpenMetaverse;
using OpenMetaverse.Packets;
using OpenSim.Framework;
using OpenSim.Region.Framework.Scenes;

namespace Ferroan.PrimEditOracle;

/// <summary>
/// Observations of SceneObjectPart appearance edits at the pinned revision.
/// </summary>
public static class Program
{
    static readonly UUID Plywood = new("89556747-24cb-43ed-920b-47caed15465f");
    static readonly JsonSerializerOptions Json = new() { WriteIndented = true };

    public static int Main(string[] args)
    {
        if (args.Length < 2 || (args[0] != "generate" && args[0] != "verify"))
        {
            Console.Error.WriteLine("usage: PrimEditOracle generate|verify <fixtures/prim-edit> --revision <sha>");
            return 2;
        }
        string revision = Revision(args);
        string directory = args[1];
        Directory.CreateDirectory(directory);
        JsonArray cases = Observe();
        string text = cases.ToJsonString(Json) + "\n";
        string digest = Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(text))).ToLowerInvariant();
        string casesPath = Path.Combine(directory, "cases.json");
        string digestPath = Path.Combine(directory, "digest.txt");
        if (args[0] == "generate")
        {
            File.WriteAllText(casesPath, text);
            File.WriteAllText(digestPath, digest + "\n");
            File.WriteAllText(Path.Combine(directory, "revision.txt"), revision + "\n");
            Console.WriteLine($"prim-edit: {cases.Count} cases, digest {digest}");
            return 0;
        }
        string stored = File.ReadAllText(casesPath);
        string storedDigest = File.ReadAllText(digestPath).Trim();
        if (stored != text || storedDigest != digest)
        {
            Console.Error.WriteLine("prim-edit: fixture does not match this revision");
            return 1;
        }
        string storedRevision = File.Exists(Path.Combine(directory, "revision.txt"))
            ? File.ReadAllText(Path.Combine(directory, "revision.txt")).Trim()
            : "";
        if (storedRevision != revision)
        {
            Console.Error.WriteLine("prim-edit: revision.txt does not match");
            return 1;
        }
        Console.WriteLine($"prim-edit: {cases.Count} cases match");
        return 0;
    }

    static string Revision(string[] args)
    {
        for (int i = 0; i < args.Length - 1; i++)
        {
            if (args[i] == "--revision")
                return args[i + 1];
        }
        return "";
    }

    static JsonArray Observe()
    {
        var cases = new JsonArray();
        byte[] plywood = new Primitive.TextureEntry(Plywood).GetBytes();
        var red = new Primitive.TextureEntry(Plywood);
        red.DefaultTexture.RGBA = new Color4(1f, 0f, 0f, 1f);
        cases.Add(Texture("box-colour", Box(), plywood, red.GetBytes(), plywood));

        cases.Add(Texture("box-unchanged", Box(), plywood, plywood, plywood));

        var materialsOnly = new Primitive.TextureEntry(Plywood);
        materialsOnly.DefaultTexture.MaterialID = new UUID("aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa");
        cases.Add(Texture("material-id-ignored", Box(), plywood, materialsOnly.GetBytes(), plywood));

        var faced = new Primitive.TextureEntry(Plywood);
        faced.CreateFace(0).RGBA = new Color4(0f, 1f, 0f, 1f);
        cases.Add(Texture("sphere-face0", Sphere(), plywood, faced.GetBytes(), plywood));

        cases.Add(Texture("empty-entry", Box(), plywood, Array.Empty<byte>(), plywood));

        var hollow = Box();
        hollow["profile_hollow"] = 100;
        cases.Add(Texture("hollow-box", hollow, plywood, plywood, plywood));

        byte[] sculpt = new byte[17];
        sculpt[16] = 1;
        byte[] sculptBlob = Extra(new byte[] { 0 }, 0x30, true, sculpt);
        var sculptShape = Box();
        cases.Add(Texture("sculpt-side", sculptShape, plywood, plywood, plywood, sculptBlob));

        byte[] mesh = new byte[17];
        mesh[16] = 5;
        byte[] meshBlob = Extra(new byte[] { 0 }, 0x30, true, mesh);
        cases.Add(Texture("mesh-sides", Box(), plywood, plywood, plywood, meshBlob));

        var meshTriangle = Box();
        meshTriangle["profile_curve"] = 1 | 0x30;
        cases.Add(Texture("mesh-triangle-hollow", meshTriangle, plywood, plywood, plywood, meshBlob));

        cases.Add(ShapeCase());
        cases.Add(ExtraCase("flexi-on", new byte[] { 0 }, 0x10, true, Flexi()));
        cases.Add(ExtraCase("flexi-off", Extra(new byte[] { 0 }, 0x10, true, Flexi()), 0x10, false, Array.Empty<byte>()));
        byte[] probe = Probe(0.5f, 2f, 3);
        byte[] withProbe = Extra(new byte[] { 0 }, 0x90, true, probe);
        cases.Add(ExtraCase("probe-on", new byte[] { 0 }, 0x90, true, probe));
        cases.Add(ExtraCase("probe-short-keeps", withProbe, 0x90, true, new byte[] { 1, 2 }));
        byte[] oneMaterial = MaterialEntry();
        byte[] withMaterial = Extra(new byte[] { 0 }, 0x80, true, oneMaterial);
        cases.Add(ExtraCase("materials-on", new byte[] { 0 }, 0x80, true, oneMaterial));
        cases.Add(ExtraCase("materials-short-keeps", withMaterial, 0x80, true, new byte[] { 1, 2, 3, 4 }));
        byte[] flags = { 7, 0, 0, 0 };
        byte[] withFlags = Extra(new byte[] { 0 }, 0x70, true, flags);
        cases.Add(ExtraCase("mesh-flags-short", withFlags, 0x70, true, new byte[] { 0xff }));
        cases.Add(ClickCase(0, 4));
        cases.Add(MaterialCase(3, 0.6f, 0.5f, 0));
        cases.Add(MaterialCase(3, 0.6f, 0.5f, 3));
        cases.Add(MaterialCase(3, 0.6f, 0.5f, 9));
        return cases;
    }

    static JsonObject Box()
    {
        var fields = new JsonObject
        {
            ["path_begin"] = 0,
            ["path_end"] = 0,
            ["path_scale_x"] = 100,
            ["path_scale_y"] = 100,
            ["path_shear_x"] = 0,
            ["path_shear_y"] = 0,
            ["path_skew"] = 0,
            ["profile_begin"] = 0,
            ["profile_end"] = 0,
            ["path_curve"] = 16,
            ["profile_curve"] = 1,
            ["profile_hollow"] = 0,
            ["path_radius_offset"] = 0,
            ["path_revolutions"] = 0,
            ["path_taper_x"] = 0,
            ["path_taper_y"] = 0,
            ["path_twist"] = 0,
            ["path_twist_begin"] = 0,
        };
        return fields;
    }

    static JsonObject Sphere()
    {
        var fields = Box();
        fields["path_curve"] = 32;
        fields["profile_curve"] = 5;
        return fields;
    }

    static JsonObject Texture(string name, JsonObject shape, byte[] before, byte[] packet, byte[] fallback, byte[] extra = null)
    {
        extra ??= new byte[] { 0 };
        var part = Part(shape, before, extra);
        int sides = part.GetNumberOfSides();
        byte[] after = null;
        try
        {
            part.UpdateTextureEntry(packet);
        }
        catch (NullReferenceException)
        {
        }
        if (part.Shape.TextureEntry == null || !part.Shape.TextureEntry.AsSpan().SequenceEqual(before))
            after = part.Shape.TextureEntry ?? fallback;
        var row = new JsonObject
        {
            ["name"] = name,
            ["kind"] = "texture",
            ["extra"] = Hex(extra),
            ["before"] = Hex(before),
            ["packet"] = Hex(packet),
            ["after"] = after == null ? null : Hex(after),
            ["sides"] = sides,
        };
        foreach (var field in shape)
            row[field.Key] = field.Value?.DeepClone();
        return row;
    }

    static JsonObject ShapeCase()
    {
        var before = Box();
        var packet = Box();
        packet["path_begin"] = 1000;
        packet["path_curve"] = 32;
        packet["profile_hollow"] = 200;
        packet["path_twist"] = -3;
        var shape = ApplyShape(new PrimitiveBaseShape(), before);
        var part = new SceneObjectPart { Shape = shape };
        var block = Block(packet);
        try
        {
            part.UpdateShape(block);
        }
        catch (NullReferenceException)
        {
        }
        var after = ReadShape(part.Shape);
        return new JsonObject
        {
            ["name"] = "path-cut",
            ["kind"] = "shape",
            ["before"] = before,
            ["packet"] = packet,
            ["after"] = after,
        };
    }

    static JsonObject ExtraCase(string name, byte[] before, ushort type, bool inUse, byte[] data)
    {
        byte[] after = Extra(before, type, inUse, data);
        return new JsonObject
        {
            ["name"] = name,
            ["kind"] = "extra",
            ["before"] = Hex(before),
            ["type"] = type,
            ["in_use"] = inUse,
            ["data"] = Hex(data),
            ["after"] = Hex(after),
        };
    }

    static byte[] Extra(byte[] before, ushort type, bool inUse, byte[] data)
    {
        var shape = new PrimitiveBaseShape { ExtraParams = before };
        shape.ReadInUpdateExtraParam(type, inUse, data);
        return shape.ExtraParams;
    }

    static JsonObject ClickCase(byte before, byte action)
    {
        var part = new SceneObjectPart { ClickAction = before };
        part.ClickAction = action;
        return new JsonObject
        {
            ["name"] = "click",
            ["kind"] = "click",
            ["before"] = before,
            ["action"] = action,
            ["after"] = part.ClickAction,
        };
    }

    static JsonObject MaterialCase(byte before, float friction, float restitution, byte next)
    {
        var part = new SceneObjectPart();
        part.Material = before;
        part.Friction = friction;
        part.Restitution = restitution;
        byte started = part.Material;
        float startedFriction = part.Friction;
        float startedBounce = part.Restitution;
        bool threw = false;
        try
        {
            part.Material = next;
        }
        catch (NullReferenceException)
        {
            threw = true;
        }
        bool full = part.Material != started || part.Friction != startedFriction || part.Restitution != startedBounce;
        return new JsonObject
        {
            ["name"] = $"material-{next}",
            ["kind"] = "material",
            ["before_material"] = started,
            ["before_friction_bits"] = BitConverter.SingleToInt32Bits(startedFriction),
            ["before_restitution_bits"] = BitConverter.SingleToInt32Bits(startedBounce),
            ["next"] = next,
            ["after_material"] = part.Material,
            ["after_friction_bits"] = BitConverter.SingleToInt32Bits(part.Friction),
            ["after_restitution_bits"] = BitConverter.SingleToInt32Bits(part.Restitution),
            ["full"] = full,
            ["threw"] = threw,
        };
    }

    static SceneObjectPart Part(JsonObject shape, byte[] texture, byte[] extra)
    {
        var prim = ApplyShape(new PrimitiveBaseShape(), shape);
        prim.TextureEntry = texture;
        prim.ExtraParams = extra;
        return new SceneObjectPart { Shape = prim };
    }

    static PrimitiveBaseShape ApplyShape(PrimitiveBaseShape shape, JsonObject fields)
    {
        shape.PathBegin = U16(fields, "path_begin");
        shape.PathEnd = U16(fields, "path_end");
        shape.PathScaleX = U8(fields, "path_scale_x");
        shape.PathScaleY = U8(fields, "path_scale_y");
        shape.PathShearX = U8(fields, "path_shear_x");
        shape.PathShearY = U8(fields, "path_shear_y");
        shape.PathSkew = I8(fields, "path_skew");
        shape.ProfileBegin = U16(fields, "profile_begin");
        shape.ProfileEnd = U16(fields, "profile_end");
        shape.PathCurve = U8(fields, "path_curve");
        shape.ProfileCurve = U8(fields, "profile_curve");
        shape.ProfileHollow = U16(fields, "profile_hollow");
        shape.PathRadiusOffset = I8(fields, "path_radius_offset");
        shape.PathRevolutions = U8(fields, "path_revolutions");
        shape.PathTaperX = I8(fields, "path_taper_x");
        shape.PathTaperY = I8(fields, "path_taper_y");
        shape.PathTwist = I8(fields, "path_twist");
        shape.PathTwistBegin = I8(fields, "path_twist_begin");
        return shape;
    }

    static JsonObject ReadShape(PrimitiveBaseShape shape)
    {
        return new JsonObject
        {
            ["path_begin"] = shape.PathBegin,
            ["path_end"] = shape.PathEnd,
            ["path_scale_x"] = shape.PathScaleX,
            ["path_scale_y"] = shape.PathScaleY,
            ["path_shear_x"] = shape.PathShearX,
            ["path_shear_y"] = shape.PathShearY,
            ["path_skew"] = shape.PathSkew,
            ["profile_begin"] = shape.ProfileBegin,
            ["profile_end"] = shape.ProfileEnd,
            ["path_curve"] = shape.PathCurve,
            ["profile_curve"] = shape.ProfileCurve,
            ["profile_hollow"] = shape.ProfileHollow,
            ["path_radius_offset"] = shape.PathRadiusOffset,
            ["path_revolutions"] = shape.PathRevolutions,
            ["path_taper_x"] = shape.PathTaperX,
            ["path_taper_y"] = shape.PathTaperY,
            ["path_twist"] = shape.PathTwist,
            ["path_twist_begin"] = shape.PathTwistBegin,
        };
    }

    static ObjectShapePacket.ObjectDataBlock Block(JsonObject fields)
    {
        return new ObjectShapePacket.ObjectDataBlock
        {
            PathBegin = U16(fields, "path_begin"),
            PathEnd = U16(fields, "path_end"),
            PathScaleX = U8(fields, "path_scale_x"),
            PathScaleY = U8(fields, "path_scale_y"),
            PathShearX = U8(fields, "path_shear_x"),
            PathShearY = U8(fields, "path_shear_y"),
            PathSkew = I8(fields, "path_skew"),
            ProfileBegin = U16(fields, "profile_begin"),
            ProfileEnd = U16(fields, "profile_end"),
            PathCurve = U8(fields, "path_curve"),
            ProfileCurve = U8(fields, "profile_curve"),
            ProfileHollow = U16(fields, "profile_hollow"),
            PathRadiusOffset = I8(fields, "path_radius_offset"),
            PathRevolutions = U8(fields, "path_revolutions"),
            PathTaperX = I8(fields, "path_taper_x"),
            PathTaperY = I8(fields, "path_taper_y"),
            PathTwist = I8(fields, "path_twist"),
            PathTwistBegin = I8(fields, "path_twist_begin"),
        };
    }

    static byte[] Flexi()
    {
        var data = new byte[16];
        data[0] = 20;
        data[1] = 10;
        data[2] = 100;
        data[3] = 5;
        return data;
    }

    static byte[] Probe(float ambiance, float clip, byte flags)
    {
        var data = new byte[9];
        BitConverter.TryWriteBytes(data.AsSpan(0, 4), ambiance);
        BitConverter.TryWriteBytes(data.AsSpan(4, 4), clip);
        data[8] = flags;
        return data;
    }

    static byte[] MaterialEntry()
    {
        var data = new byte[18];
        data[0] = 1;
        data[1] = 0;
        data[2] = 0x11;
        return data;
    }

    static ushort U16(JsonObject fields, string name) => (ushort)fields[name].GetValue<int>();
    static byte U8(JsonObject fields, string name) => (byte)fields[name].GetValue<int>();
    static sbyte I8(JsonObject fields, string name) => (sbyte)fields[name].GetValue<int>();

    static string Hex(byte[] data) => Convert.ToHexString(data).ToLowerInvariant();
}
